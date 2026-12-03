//! UI regression walk: pointer interactions over a whole editor, as the
//! window delivers them, with the checks every app runs before a merge.
//!
//! At points on a grid over each page the walk hovers, right-clicks,
//! left-clicks and drags. After each it checks that:
//! - the frame the window would show (`render_frame`, only the damaged
//!   parts repainted) equals a full render: nothing is left stale (a step,
//!   a list highlight, a marker) and nothing waits for another repaint;
//! - a menu opened for a large area opens at the pointer, sized to its
//!   items (no wider than [`Walk::max_menu_w`]);
//! - nothing panics.

use crate::app::{App, MouseButton, UiEvent};
use tiny_skia::Pixmap;

/// An editor as the window drives it.
pub trait Harness {
    fn app(&mut self) -> &mut App;
    /// One event, as the window hands it over.
    fn handle(&mut self, ev: &UiEvent);
    /// What a window frame does between events (commands handed to the
    /// link, animations, syncs).
    fn frame(&mut self);
    /// The window's frame: only the damaged parts repainted.
    fn render_frame(&mut self, scale: f32) -> Pixmap;
    /// A complete fresh frame.
    fn render(&mut self, scale: f32) -> Pixmap;
    /// Escape: closes a menu (and whatever the editor closes with it).
    fn escape(&mut self) {
        self.app().escape();
    }
}

/// The walk's settings.
#[derive(Clone, Debug)]
pub struct Walk {
    /// Grid spacing in pixels (x, y).
    pub step: (i32, i32),
    /// Device scale of the frames compared.
    pub scale: f32,
    /// No menu for a large area is wider than this (a menu under a button
    /// is as wide as its items or the button).
    pub max_menu_w: f32,
    /// Pixels differing by more than this between a frame and a full render
    /// count: a region repaint matches a full one up to anti-aliasing
    /// rounding (`render_region`), a few levels at an edge.
    pub tolerance: u8,
    /// Fewer stale pixels than this are rounding too (the ends of a thin
    /// line at a fractional place); a stale cell, highlight or marker is
    /// hundreds.
    pub min_pixels: usize,
    /// The drag distance in pixels (right and down).
    pub drag: f32,
}

impl Default for Walk {
    fn default() -> Walk {
        Walk { step: (53, 41), scale: 1.0, max_menu_w: 400.0, tolerance: 6, min_pixels: 16, drag: 24.0 }
    }
}

/// What the walk found wrong, one line each.
#[derive(Default, Debug)]
pub struct Report {
    pub failures: Vec<String>,
    /// Interactions done, partial frames compared and menus seen.
    pub interactions: usize,
    pub frames: usize,
    pub menus: usize,
}

impl Report {
    /// Panic with the failures (the first `limit` listed).
    pub fn assert_clean(&self, limit: usize) {
        if !self.failures.is_empty() {
            let shown: Vec<&str> = self.failures.iter().take(limit).map(String::as_str).collect();
            panic!("UI walk: {} failures ({} interactions, {} frames, {} menus):\n{}", self.failures.len(), self.interactions, self.frames, self.menus, shown.join("\n"));
        }
    }
}

/// The bounding box and count of the pixels that differ by more than `tol`.
fn diff_box(a: &Pixmap, b: &Pixmap, tol: u8) -> Option<(usize, usize, usize, usize, usize)> {
    if a.width() != b.width() || a.height() != b.height() {
        return Some((0, 0, b.width() as usize, b.height() as usize, usize::MAX));
    }
    let w = a.width() as usize;
    let (mut x0, mut y0, mut x1, mut y1, mut n) = (usize::MAX, usize::MAX, 0, 0, 0);
    for (i, (p, q)) in a.data().as_chunks::<4>().0.iter().zip(b.data().as_chunks::<4>().0).enumerate() {
        if p.iter().zip(q).any(|(u, v)| u.abs_diff(*v) > tol) {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            n += 1;
        }
    }
    (n > 0).then_some((x0, y0, x1, y1, n))
}

/// Walk the page the harness shows now; `page` names it in the report.
pub fn walk_page<H: Harness>(h: &mut H, page: &str, walk: &Walk, report: &mut Report) {
    h.frame();
    let _ = h.render(walk.scale);
    let (w, hgt) = h.app().size();
    let mut y = walk.step.1 / 2;
    while y < hgt {
        let mut x = walk.step.0 / 2;
        while x < w {
            point(h, page, walk, report, x as f32, y as f32);
            x += walk.step.0;
        }
        y += walk.step.1;
    }
}

fn send<H: Harness>(h: &mut H, evs: Vec<UiEvent>) {
    for e in evs {
        h.handle(&e);
    }
    h.frame();
}

fn point<H: Harness>(h: &mut H, page: &str, walk: &Walk, report: &mut Report, x: f32, y: f32) {
    let at = format!("{page} ({x},{y})");
    // Hover.
    let ev = h.app().mouse_move(x, y);
    send(h, ev);
    check(h, &format!("{at} hover"), walk, report);
    // Right click: a menu, checked and closed.
    let ev = h.app().mouse_down(MouseButton::Right);
    send(h, ev);
    let ev = h.app().mouse_up(MouseButton::Right);
    send(h, ev);
    menu(h, &format!("{at} right click"), walk, report, x, y);
    check(h, &format!("{at} right click"), walk, report);
    close_menu(h, &format!("{at} right click"), walk, report);
    // Left click.
    let ev = h.app().mouse_move(x, y);
    send(h, ev);
    let ev = h.app().mouse_down(MouseButton::Left);
    send(h, ev);
    check(h, &format!("{at} left press"), walk, report);
    let ev = h.app().mouse_up(MouseButton::Left);
    send(h, ev);
    menu(h, &format!("{at} left click"), walk, report, x, y);
    check(h, &format!("{at} left click"), walk, report);
    close_menu(h, &format!("{at} left click"), walk, report);
    // Drag right and down, frame by frame.
    let ev = h.app().mouse_move(x, y);
    send(h, ev);
    let ev = h.app().mouse_down(MouseButton::Left);
    send(h, ev);
    for k in 1..=3 {
        let d = walk.drag * k as f32 / 3.0;
        let ev = h.app().mouse_move(x + d, y + d);
        send(h, ev);
        check(h, &format!("{at} drag {k}/3"), walk, report);
    }
    let ev = h.app().mouse_up(MouseButton::Left);
    send(h, ev);
    check(h, &format!("{at} drag release"), walk, report);
    close_menu(h, &format!("{at} drag"), walk, report);
    report.interactions += 4;
}

/// The window's frame equals a full render.
fn check<H: Harness>(h: &mut H, what: &str, walk: &Walk, report: &mut Report) {
    let partial = h.render_frame(walk.scale);
    // A whole repaint is a full render already.
    let Some(damage) = h.app().frame_damage.clone() else { return };
    let full = h.render(walk.scale);
    report.frames += 1;
    if let Some((x0, y0, x1, y1, n)) = diff_box(&partial, &full, walk.tolerance).filter(|d| d.4 >= walk.min_pixels) {
        let (cx, cy) = (((x0 + x1) / 2) as f32 / walk.scale, ((y0 + y1) / 2) as f32 / walk.scale);
        let under = controls_at(h.app(), cx as i32, cy as i32);
        report.failures.push(format!("{what}: {n} pixels stale in ({x0},{y0})-({x1},{y1}) (device px) over [{under}], repainted {damage:?}"));
    }
}

/// The visible controls under a point (root coordinates), outermost first.
fn controls_at(app: &App, x: i32, y: i32) -> String {
    fn walk(app: &App, c: &crate::ctrl::Ctrl, path: &mut Vec<usize>, x: i32, y: i32, out: &mut Vec<String>) {
        for (i, ch) in c.children.iter().enumerate() {
            path.push(i);
            if ch.visible {
                let r = app.abs_rect(path);
                if r.x <= x && x < r.x + r.w && r.y <= y && y < r.y + r.h && !(ch.name.is_empty() && ch.overload.is_empty()) {
                    out.push(format!("{} {} {:?}", if ch.overload.is_empty() { &ch.name } else { &ch.overload }, ch.class, (r.x, r.y, r.w, r.h)));
                }
                walk(app, ch, path, x, y, out);
            }
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(app, &app.root, &mut Vec::new(), x, y, &mut out);
    out.join(", ")
}

/// An open menu's place and width.
fn menu<H: Harness>(h: &mut H, what: &str, walk: &Walk, report: &mut Report, x: f32, y: f32) {
    let app = h.app();
    let Some(m) = app.menu.as_ref() else { return };
    report.menus += 1;
    let (rw, rh) = (app.root.rect.w as f32, app.root.rect.h as f32);
    let anchor = app.ctrl(&m.anchor).cloned().unwrap_or_default();
    let first = m.items.first().cloned().unwrap_or_default();
    if crate::app::menu_at_pointer(&anchor) {
        if m.w > walk.max_menu_w {
            report.failures.push(format!("{what}: menu \"{first}\" for the large area {} is {} px wide", anchor.name, m.w));
        }
        let at = crate::app::menu_origin((x, y), (m.w, m.height()), (rw, rh));
        if (m.x, m.y) != at {
            report.failures.push(format!("{what}: menu \"{first}\" for the large area {} opens at ({},{}), not at the pointer", anchor.name, m.x, m.y));
        }
    }
}

/// Close a menu the interaction left open, as Escape does, and check that
/// frame too.
fn close_menu<H: Harness>(h: &mut H, what: &str, walk: &Walk, report: &mut Report) {
    if h.app().menu.is_some() {
        h.escape();
        h.frame();
        check(h, &format!("{what}, menu closed"), walk, report);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differing_pixels_are_boxed_within_the_tolerance() {
        let mut a = Pixmap::new(4, 3).unwrap();
        let mut b = a.clone();
        assert_eq!(diff_box(&a, &b, 2), None);
        b.data_mut()[(4 + 2) * 4] = 3;
        assert_eq!(diff_box(&a, &b, 2), Some((2, 1, 2, 1, 1)));
        a.data_mut()[(4 + 2) * 4] = 1;
        assert_eq!(diff_box(&a, &b, 2), None);
    }
}
