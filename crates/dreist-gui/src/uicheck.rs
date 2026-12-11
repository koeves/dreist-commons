//! UI regression checks: drive an editor through the same pointer and key
//! calls the window makes, draw each frame the way the window does (only
//! the damaged parts when it can) and check after every step that
//!
//! - the frame shows what a complete fresh frame shows (no change waits
//!   for an unrelated repaint),
//! - every pixel that changed lies in the damage the window presents
//!   ([`App::frame_damage`]), so nothing stale stays on screen,
//! - an open menu fits the window and is no wider than its items need.
//!
//! The editors' regression suites run these at several window sizes and
//! UI scales.

use crate::app::{App, MouseButton, UiEvent};
use crate::ctrl::{Ctrl, Rect};
use crate::keys::{Key, Keyed, Target};
use tiny_skia::Pixmap;

/// What a [`Driver`] drives: the editor as the window sees it
/// ([`crate::window::WindowApp`] without a window).
pub trait Subject: Target {
    /// Once per frame before drawing (commands out, state in).
    fn frame(&mut self) {}
    /// The window's frame: only damaged parts repainted unless the app is
    /// dirty.
    fn render(&mut self, scale: f32) -> &Pixmap;
    /// Keys the editor does not use stay with it (a standalone app).
    fn captures_keys(&self) -> bool {
        false
    }
}

/// The widest a context menu may be (popup buttons' menus take their
/// button's width and are not held to it).
pub const MENU_MAX: f32 = 400.0;

/// How far (root units) a context menu may open from the pointer that
/// opened it.
pub const MENU_REACH: f32 = 40.0;

/// Failures kept before checking stops (a broken repaint fails every
/// frame after it).
pub const MAX_FAILURES: usize = 20;

/// A failed check.
#[derive(Debug, Clone)]
pub struct Failure {
    /// The step that drew the frame.
    pub step: String,
    pub what: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "after {}: {}", self.step, self.what)
    }
}

/// Drives a [`Subject`] and checks every frame it draws.
pub struct Driver<S: Subject> {
    pub s: S,
    /// The display's scale (2 on a Retina screen); the app's
    /// [`App::ui_scale`] multiplies it, as in the window.
    pub scale: f32,
    /// Where checks failed (the suite asserts it stays empty); checking
    /// stops after [`MAX_FAILURES`] until [`Driver::take_failures`].
    pub failures: Vec<Failure>,
    /// Frames checked so far.
    pub frames: usize,
    /// The frame on screen.
    shown: Option<Pixmap>,
    /// The step since the last frame, for messages.
    step: String,
    /// Files with the frames of failures go here (`DREIST_UICHECK_OUT`).
    out: Option<std::path::PathBuf>,
    /// The menu the last frame showed (its anchor and items).
    menu_seen: Option<(Vec<usize>, Vec<String>)>,
}

/// Numbers the saved failure frames.
static OUT_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Pixels whose colour differs by more than this (any channel) differ.
const TOLERANCE: u8 = 8;

/// Differences of at most this many pixels (at scale 1) are rounding
/// noise: anti-aliasing and glyph placement differ by a pixel between a
/// partly and a completely drawn frame. A missed repaint leaves more.
const NOISE: f32 = 24.0;

impl<S: Subject> Driver<S> {
    /// A driver drawing at display scale `scale`; draws the first frame.
    pub fn new(s: S, scale: f32) -> Driver<S> {
        let out = std::env::var_os("DREIST_UICHECK_OUT").map(std::path::PathBuf::from);
        let mut d = Driver { s, scale, failures: Vec::new(), frames: 0, shown: None, step: "start".into(), out, menu_seen: None };
        d.s.app().dirty = true;
        d.frame();
        d
    }

    pub fn app(&mut self) -> &mut App {
        self.s.app()
    }

    /// Names the next steps in failure messages.
    pub fn step(&mut self, what: impl Into<String>) {
        self.step = what.into();
    }

    /// The failures so far, cleared.
    pub fn take_failures(&mut self) -> Vec<Failure> {
        std::mem::take(&mut self.failures)
    }

    /// Panics with every failure so far.
    pub fn assert_clean(&mut self) {
        let f = self.take_failures();
        assert!(f.is_empty(), "{} UI check(s) failed:\n{}", f.len(), f.iter().map(|f| format!("  {f}")).collect::<Vec<_>>().join("\n"));
    }

    fn scale_now(&mut self) -> f32 {
        self.scale * self.s.app().ui_scale.max(0.25)
    }

    fn send(&mut self, events: Vec<UiEvent>) {
        for e in &events {
            self.s.event(e);
        }
    }

    /// The tooltip of the control under the pointer, as the window asks
    /// for it after pointer input.
    fn tooltip(&mut self) {
        let path = self.s.app().tooltip_target();
        self.s.event(&UiEvent::ToolTip { path });
    }

    /// The window resized to `w` x `h` (root units) and drew.
    pub fn resize(&mut self, w: i32, h: i32) {
        self.step(format!("resize to {w}x{h}"));
        let app = self.s.app();
        app.resize(w, h);
        app.dirty = true;
        self.frame();
    }

    /// The display scale changed (a move to another screen) and the window
    /// drew.
    pub fn set_scale(&mut self, scale: f32) {
        self.step(format!("display scale {scale}"));
        self.scale = scale;
        self.s.app().dirty = true;
        self.frame();
    }

    /// The pointer moved to `x`, `y` (root units) and a frame drew.
    pub fn move_to(&mut self, x: f32, y: f32) {
        let ev = self.s.app().mouse_move(x, y);
        self.send(ev);
        self.tooltip();
        self.frame();
    }

    /// A button went down where the pointer is, and a frame drew.
    pub fn press(&mut self, b: MouseButton) {
        let ev = self.s.app().mouse_down(b);
        self.send(ev);
        self.tooltip();
        self.frame();
    }

    /// A button came up, and a frame drew.
    pub fn release(&mut self, b: MouseButton) {
        let ev = self.s.app().mouse_up(b);
        self.send(ev);
        self.frame();
    }

    /// A click (left or right) at `x`, `y`, a frame after each part.
    pub fn click_at(&mut self, x: f32, y: f32, b: MouseButton) {
        self.move_to(x, y);
        self.press(b);
        self.release(b);
    }

    /// A left click at the middle of the control at `path`.
    pub fn click(&mut self, path: &[usize]) {
        let (x, y) = self.centre(path);
        self.click_at(x, y, MouseButton::Left);
    }

    /// A right click at the middle of the control at `path`.
    pub fn right_click(&mut self, path: &[usize]) {
        let (x, y) = self.centre(path);
        self.click_at(x, y, MouseButton::Right);
    }

    /// A left drag from one point to another in `steps` moves, a frame
    /// after each.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32), steps: usize) {
        self.move_to(from.0, from.1);
        self.press(MouseButton::Left);
        let n = steps.max(1);
        for k in 1..=n {
            let t = k as f32 / n as f32;
            self.move_to(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        }
        self.release(MouseButton::Left);
    }

    /// Files dragged in from outside over `x`, `y` and dropped there.
    pub fn drop_files(&mut self, x: f32, y: f32, files: Vec<std::path::PathBuf>) {
        let ev = self.s.app().files(x, y, files.clone(), false);
        self.send(ev);
        self.frame();
        let ev = self.s.app().files(x, y, files, true);
        self.send(ev);
        self.frame();
    }

    /// The wheel turned where the pointer is (lines, positive up / left).
    pub fn wheel(&mut self, dx: f32, dy: f32) {
        let ev = self.s.app().mouse_scroll(dx, dy, true);
        self.send(ev);
        self.tooltip();
        self.frame();
    }

    /// A key press with the modifiers in [`App::mods`], and a frame.
    pub fn key(&mut self, key: Key) {
        let captures = self.s.captures_keys();
        if let Keyed::Edit(Some(k)) = crate::keys::key_down(&mut self.s, &key, captures) {
            // The window's text box shortcuts that need no clipboard.
            let app = self.s.app();
            let shift = app.mods.shift;
            match k.as_str() {
                "a" => app.edit_select_all(),
                "z" => app.edit_undo(shift),
                _ => {}
            }
        }
        self.frame();
    }

    /// Typed text, a key per character.
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Char { text: c.to_string(), shortcut: None });
        }
    }

    /// A key with the shortcut modifier (command on macOS, else control)
    /// held.
    pub fn cmd_key(&mut self, c: &str) {
        self.s.app().mods.cmd = true;
        self.key(Key::char(c));
        self.s.app().mods.cmd = false;
    }

    /// The middle of the control at `path`, root units.
    pub fn centre(&mut self, path: &[usize]) -> (f32, f32) {
        let r = self.s.app().abs_rect(path);
        (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0)
    }

    /// Frames until nothing more animates (at most `n`), each checked.
    pub fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.frame();
            if !self.s.app().needs_redraw() {
                break;
            }
        }
    }

    /// One window frame, checked: the subject's frame hook, then the frame
    /// drawn as the window draws it, then a complete fresh frame to
    /// compare with.
    pub fn frame(&mut self) {
        self.s.frame();
        if std::mem::take(&mut self.s.app().resize_request) {
            self.s.app().dirty = true;
        }
        let scale = self.scale_now();
        self.frames += 1;
        let drew = self.s.app().needs_redraw() || self.shown.is_none();
        let frame = if drew { self.s.render(scale).clone() } else { self.shown.clone().expect("frame") };
        let full_frame = self.s.app().frame_damage.is_none();
        let damage: Option<Vec<(u32, u32, u32, u32)>> = if drew && !full_frame {
            let app = self.s.app();
            Some(app.frame_damage.as_ref().map(|rs| rs.iter().filter_map(|&r| crate::device_cover(&app.root, scale, r)).collect()).unwrap_or_default())
        } else if drew {
            None
        } else {
            Some(Vec::new())
        };
        let check = self.failures.len() < MAX_FAILURES;
        if check {
            if let (Some(shown), Some(damage)) = (&self.shown, &damage) {
                if let Some(bad) = changed_outside(shown, &frame, damage).filter(|b| b.4 as f32 > NOISE * scale * scale) {
                    self.fail(format!("pixels changed outside the presented damage at {bad:?} (device px x, y, w, h, count; damage {damage:?})"), Some((&frame, None)));
                }
            }
        }
        // A complete frame of the same state.
        self.s.app().dirty = true;
        let fresh = self.s.render(scale).clone();
        if check {
            if let Some(bad) = differs(&frame, &fresh).filter(|b| b.4 as f32 > NOISE * scale * scale) {
                let what = match &damage {
                    Some(d) if drew => format!("the partly repainted frame (damage {d:?})"),
                    Some(_) => "the frame (nothing asked for a repaint)".to_string(),
                    None => "the complete frame drawn in place".to_string(),
                };
                self.fail(format!("{what} differs from a complete frame at {bad:?} (device px x, y, w, h, count)"), Some((&frame, Some(&fresh))));
            }
            self.check_menu();
        }
        self.shown = Some(fresh);
    }

    /// An open menu fits the window; a context menu (not a popup button's)
    /// is at most [`MENU_MAX`] wide and opens at the pointer.
    fn check_menu(&mut self) {
        let app = self.s.app();
        let Some(m) = app.menu.clone() else {
            self.menu_seen = None;
            return;
        };
        let (rw, rh) = (app.root.rect.w as f32, app.root.rect.h as f32);
        let (px, py) = app.mouse_pos();
        let opened = self.menu_seen.as_ref().is_none_or(|(a, i)| *a != m.anchor || *i != m.items);
        self.menu_seen = Some((m.anchor.clone(), m.items.clone()));
        let label = m.items.iter().take(3).map(|i| i.as_str()).collect::<Vec<_>>().join(", ");
        if m.x < 0.0 || m.y < 0.0 || m.x + m.w > rw + 0.5 || m.y + m.height() > rh + 0.5 {
            self.fail(format!("the menu ({label}, ...) at ({}, {}) size {}x{} leaves the {rw}x{rh} window", m.x, m.y, m.w, m.height()), None);
            return;
        }
        // A popup button's menu, or a sub menu beside the item that opened it.
        if m.attached || m.level() > 0 {
            return;
        }
        if m.w > MENU_MAX {
            self.fail(format!("the context menu ({label}, ...) is {} wide (at most {MENU_MAX})", m.w), None);
            return;
        }
        // Where it opened: at the pointer, or moved in to fit the window.
        if opened {
            let dx = (m.x - px).max(px - (m.x + m.w)).max(0.0);
            let dy = (m.y - py).max(py - (m.y + m.height())).max(0.0);
            let pushed = m.x + m.w >= rw - 3.0 || m.y + m.height() >= rh - 1.0;
            if (dx > MENU_REACH || dy > MENU_REACH) && !pushed {
                self.fail(format!("the context menu ({label}, ...) opened at ({}, {}), {dx}, {dy} away from the pointer at ({px}, {py})", m.x, m.y), None);
            }
        }
    }

    /// Records a failure; with `DREIST_UICHECK_OUT` set, saves the frame
    /// before, the frame drawn and the complete frame there.
    fn fail(&mut self, what: String, frames: Option<(&Pixmap, Option<&Pixmap>)>) {
        if let (Some(dir), Some((drawn, fresh))) = (&self.out, frames) {
            let _ = std::fs::create_dir_all(dir);
            let n = OUT_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let _ = drawn.save_png(dir.join(format!("{n:03}-drawn.png")));
            if let Some(fresh) = fresh {
                let _ = fresh.save_png(dir.join(format!("{n:03}-complete.png")));
            }
            if let Some(before) = &self.shown {
                let _ = before.save_png(dir.join(format!("{n:03}-before.png")));
            }
            let _ = std::fs::write(dir.join(format!("{n:03}.txt")), format!("after {}: {what}\n", self.step));
        }
        // The same failure on the next frame of a step says nothing new.
        if self.failures.last().is_some_and(|f| f.step == self.step && f.what == what) {
            return;
        }
        self.failures.push(Failure { step: self.step.clone(), what });
    }

    /// Clicks every visible interactive control under `scope` (and with
    /// `right` right-clicks it too), each followed by Escape to close what
    /// it opened, every frame checked. `skip` leaves controls out (ones
    /// that would leave the editor, say). Returns how many were clicked.
    pub fn sweep(&mut self, scope: &[usize], right: bool, skip: &dyn Fn(&Ctrl) -> bool) -> usize {
        let targets: Vec<(Vec<usize>, String)> = {
            let paths = self.controls(scope);
            let app = self.s.app();
            paths.into_iter().filter_map(|p| app.ctrl(&p).filter(|c| !skip(c)).map(|c| (p.clone(), c.name.clone()))).collect()
        };
        let mut n = 0;
        for (p, name) in targets {
            for b in if right { &[MouseButton::Left, MouseButton::Right][..] } else { &[MouseButton::Left][..] } {
                // The control is still there and shown (an earlier click
                // can change the page).
                let shown = {
                    let app = self.s.app();
                    app.ctrl(&p).is_some_and(|c| c.name == name) && app.shown(&p) && {
                        let r = app.abs_rect(&p);
                        let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
                        app.hit(cx as f32, cy as f32).starts_with(&p)
                    }
                };
                if !shown {
                    continue;
                }
                let label = self.describe(&p);
                self.step(format!("{} click on {label}", if *b == MouseButton::Left { "left" } else { "right" }));
                let (x, y) = self.centre(&p);
                self.click_at(x, y, *b);
                self.step(format!("Escape after clicking {label}"));
                self.key(Key::Named("Escape"));
                if self.s.app().menu.is_some() || self.s.app().is_editing() {
                    self.key(Key::Named("Escape"));
                }
                n += 1;
            }
        }
        n
    }

    /// Opens each page of a tab group (`panel`, the pages; `buttons`, the
    /// tab buttons) by clicking its button and sweeps the page
    /// ([`Driver::sweep`]). Returns how many controls were clicked.
    pub fn sweep_tabs(&mut self, panel: &str, buttons: &str, right: bool, skip: &dyn Fn(&Ctrl) -> bool) -> usize {
        let count = self.s.app().root.find(buttons).map_or(0, |b| b.children.len());
        (0..count).map(|i| self.sweep_tab(panel, buttons, i, right, skip)).sum()
    }

    /// Opens page `i` of a tab group by clicking its button and sweeps it
    /// ([`Driver::sweep_tabs`]).
    pub fn sweep_tab(&mut self, panel: &str, buttons: &str, i: usize, right: bool, skip: &dyn Fn(&Ctrl) -> bool) -> usize {
        let (Some(pp), Some(mut b)) = (self.s.app().root.path_of(panel), self.s.app().root.path_of(buttons)) else { return 0 };
        b.push(i);
        if !self.s.app().shown(&b) {
            return 0;
        }
        let label = self.describe(&b);
        self.step(format!("tab {label}"));
        self.click(&b);
        let page = self.s.app().ctrl(&pp).and_then(|c| c.children.iter().position(|k| k.visible));
        let Some(k) = page else { return 0 };
        let mut page = pp.clone();
        page.push(k);
        self.sweep(&page, right, skip)
    }

    /// A control's name path, for messages.
    pub fn describe(&mut self, path: &[usize]) -> String {
        let app = self.s.app();
        let mut names = Vec::new();
        let mut c = &app.root;
        for &i in path {
            let Some(k) = c.children.get(i) else { break };
            c = k;
            if !c.name.is_empty() && !c.name.starts_with("Ctrl") {
                names.push(c.name.clone());
            }
        }
        let kind = if c.overload.is_empty() { &c.class } else { &c.overload };
        format!("{} ({kind})", names.join("/"))
    }

    /// Every visible, interactive control under `root` (paths from the
    /// app's root), deepest last: what a sweep clicks.
    pub fn controls(&mut self, scope: &[usize]) -> Vec<Vec<usize>> {
        let app = self.s.app();
        let mut out = Vec::new();
        if let Some(c) = app.ctrl(scope) {
            let r = app.abs_rect(scope);
            walk(c, scope.to_vec(), (r.x - c.rect.x, r.y - c.rect.y), app.root.rect, &mut out);
        }
        out
    }
}

/// Visible interactive controls inside the window, by path.
fn walk(c: &Ctrl, path: Vec<usize>, origin: (i32, i32), window: Rect, out: &mut Vec<Vec<usize>>) {
    if !c.visible {
        return;
    }
    let abs = Rect::new(origin.0 + c.rect.x, origin.1 + c.rect.y, c.rect.w, c.rect.h);
    if abs.w <= 0 || abs.h <= 0 || !abs.intersects(&Rect::new(0, 0, window.w, window.h)) {
        return;
    }
    if c.enabled && !c.passive && (crate::app::stock_interactive(&c.class) || !c.overload.is_empty()) {
        out.push(path.clone());
    }
    for (i, k) in c.children.iter().enumerate() {
        let mut p = path.clone();
        p.push(i);
        walk(k, p, (abs.x, abs.y), window, out);
    }
}

/// A box of differing pixels: x, y, width, height and how many differ.
type Diff = (u32, u32, u32, u32, u32);

/// The bounding box of the pixels that differ, if any.
fn differs(a: &Pixmap, b: &Pixmap) -> Option<Diff> {
    if (a.width(), a.height()) != (b.width(), b.height()) {
        return Some((0, 0, b.width(), b.height(), b.width() * b.height()));
    }
    bbox(a, b, |_, _| true)
}

/// The bounding box of the pixels that changed outside `damage`.
fn changed_outside(before: &Pixmap, after: &Pixmap, damage: &[(u32, u32, u32, u32)]) -> Option<Diff> {
    if (before.width(), before.height()) != (after.width(), after.height()) {
        return None;
    }
    bbox(before, after, |x, y| !damage.iter().any(|&(dx, dy, dw, dh)| x >= dx && x < dx + dw && y >= dy && y < dy + dh))
}

fn bbox(a: &Pixmap, b: &Pixmap, count: impl Fn(u32, u32) -> bool) -> Option<Diff> {
    let w = a.width();
    let mut n = 0;
    let mut bb: Option<(u32, u32, u32, u32)> = None;
    for (i, (p, q)) in a.data().as_chunks::<4>().0.iter().zip(b.data().as_chunks::<4>().0.iter()).enumerate() {
        if p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > TOLERANCE) {
            let (x, y) = (i as u32 % w, i as u32 / w);
            if count(x, y) {
                n += 1;
                bb = Some(match bb {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        }
    }
    bb.map(|(x0, y0, x1, y1)| (x0, y0, x1 - x0 + 1, y1 - y0 + 1, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bare app as a subject.
    pub(super) struct Bare(pub(super) App);

    impl Target for Bare {
        fn app(&mut self) -> &mut App {
            &mut self.0
        }
        fn event(&mut self, _: &UiEvent) {}
    }

    impl Subject for Bare {
        fn render(&mut self, scale: f32) -> &Pixmap {
            self.0.render_frame_with(scale, None)
        }
    }

    pub(super) fn app() -> Option<App> {
        let skin = crate::Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let b = Ctrl { class: "CtrlButton".into(), name: "B".into(), rect: Rect::new(20, 20, 80, 24), visible: true, enabled: true, text: "Button".into(), ..Ctrl::default() };
        let t = Ctrl { class: "CtrlTextBox".into(), name: "T".into(), rect: Rect::new(20, 60, 100, 16), visible: true, enabled: true, text: "Text".into(), ..Ctrl::default() };
        // A plain filled panel: its colour shows without fonts.
        let mut p = Ctrl { class: "CtrlPanel".into(), name: "P".into(), rect: Rect::new(150, 20, 60, 30), visible: true, enabled: true, ..Ctrl::default() };
        p.set_attr("fillColour", "#204060".into());
        let root = Ctrl { class: "root".into(), rect: Rect::new(0, 0, 400, 300), visible: true, enabled: true, children: vec![b, t, p], ..Ctrl::default() };
        Some(App::new(skin, root))
    }

    #[test]
    fn a_change_nothing_repaints_fails() {
        let Some(app) = app() else { return };
        let mut d = Driver::new(Bare(app), 1.0);
        d.assert_clean();
        // A change behind the app's back: no damage, no redraw.
        d.step("silent change");
        d.app().root.children[2].set_attr("fillColour", "#c08040".into());
        d.frame();
        let f = d.take_failures();
        assert_eq!(f.len(), 1, "{f:?}");
        assert!(f[0].what.contains("nothing asked for a repaint"), "{}", f[0]);
    }

    #[test]
    fn damage_too_small_fails() {
        let Some(app) = app() else { return };
        let mut d = Driver::new(Bare(app), 2.0);
        d.step("half damaged change");
        d.app().root.children[2].set_attr("fillColour", "#c08040".into());
        d.app().invalidate_rect(Rect::new(150, 20, 30, 30));
        d.frame();
        let f = d.take_failures();
        assert!(!f.is_empty() && f[0].what.contains("differs from a complete frame"), "{f:?}");
    }

    #[test]
    fn clicks_and_keys_pass_on_a_plain_app() {
        let Some(app) = app() else { return };
        for scale in [1.0, 1.5, 2.0] {
            let mut d = Driver::new(Bare(app_clone(&app)), scale);
            let b = vec![0];
            d.click(&b);
            d.right_click(&b);
            d.key(Key::Named("Escape"));
            d.drag((10.0, 10.0), (300.0, 200.0), 4);
            d.resize(500, 320);
            d.assert_clean();
            assert!(d.frames > 8);
        }
    }

    fn app_clone(a: &App) -> App {
        App::new(a.skin.clone(), a.root.clone())
    }
}
