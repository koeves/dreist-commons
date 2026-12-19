//! Popup menus ([re:071622], style `MenuStyle`): a list of items under
//! the control that opened it, drawn over everything else.

use crate::colour::Colour;
use crate::paint::{Painter, RectF};
use crate::style::{HAlign, StyleSheet, VAlign};

pub const MENU_STYLE: &str = "MenuStyle";
/// Leading marker of a slider item ([re:2b6ca2]): the rest
/// is the value 0..1.
pub const SLIDER: char = '\u{1}';
/// Slider item size ([re:2b6ca2] 120 × 15).
const SLIDER_W: f32 = 120.0;
const SLIDER_H: f32 = 15.0;

/// A slider item showing `v`.
pub fn slider_item(v: f32) -> String {
    format!("{SLIDER}{:.4}", v.clamp(0.0, 1.0))
}

/// Leading marker of a colour grid item ([re:2aab61]): the
/// rest is `cols;rows;` and the colours (`#rrggbb`, empty = transparent)
/// separated by `,`. A menu with one shows only the grid; its cells are
/// the selectable indices.
pub const GRID: char = '\u{3}';
/// Grid cell size and pitch ([re:2aab61] constructor [re:6db137]:
/// 12 × 12 cells every 14 px from (2, 2); item size cols·14 + 6 ×
/// rows·14 + 2, [re:ce04b6]).
const CELL: f32 = 12.0;
const PITCH: f32 = 14.0;

/// A colour grid item of `colours` (None = transparent) in `cols` columns.
pub fn colour_grid(colours: &[Option<Colour>], cols: usize) -> String {
    let rows = colours.len().div_ceil(cols.max(1));
    let list: Vec<String> = colours.iter().map(|c| c.map(|c| format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)).unwrap_or_default()).collect();
    format!("{GRID}{cols};{rows};{}", list.join(","))
}

struct Grid {
    cols: usize,
    rows: usize,
    colours: Vec<Option<Colour>>,
}

fn grid(item: &str) -> Option<Grid> {
    let rest = item.strip_prefix(GRID)?;
    let mut it = rest.splitn(3, ';');
    let cols = it.next()?.parse().ok()?;
    let rows = it.next()?.parse().ok()?;
    let colours =
        it.next()?.split(',').map(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok().filter(|_| !c.is_empty()).map(|v| Colour::rgba((v >> 16) as u8, (v >> 8) as u8, v as u8, 255))).collect();
    Some(Grid { cols, rows, colours })
}

/// Leading marker of a pattern picture item ([re:7b2e94], the pattern
/// templates of an Insert menu): the rest is one `1` (on) or `0` (off)
/// per step. The item shows only the picture.
pub const PATTERN: char = '\u{4}';
/// A step's box: one every 10 px, 11 × 8, on steps filled 7 × 4 inside.
const STEP_PITCH: f32 = 10.0;
const STEP_W: f32 = 11.0;
const STEP_H: f32 = 8.0;

/// A pattern picture item of `steps`.
pub fn pattern_item(steps: &[bool]) -> String {
    std::iter::once(PATTERN).chain(steps.iter().map(|&on| if on { '1' } else { '0' })).collect()
}

/// The steps of a pattern picture item, if it is one.
pub fn pattern_steps(item: &str) -> Option<Vec<bool>> {
    let rest = item.strip_prefix(DISABLED).unwrap_or(item).strip_prefix(PATTERN)?;
    Some(rest.chars().map(|c| c == '1').collect())
}

/// The picture's width ([re:7b2e94]: 11 per step).
fn picture_w(item: &str) -> f32 {
    pattern_steps(item).map_or(0.0, |s| s.len() as f32 * STEP_W)
}

/// The value of a slider item, if it is one.
pub fn slider_value(item: &str) -> Option<f32> {
    item.strip_prefix(SLIDER).and_then(|v| v.parse().ok())
}
/// Row height ([re:5bef62]: every row is at
/// least 20 px; text rows take max(font height, 20)).
pub const ITEM_H: f32 = 20.0;
/// Check item icon column ([re:cbc42a]
/// [re:02414f]: 20 × 20).
const CHECK_W: f32 = 20.0;
/// Sub menu indicator column ([re:006869]:
/// 20 when the item has a sub menu; the column is laid out 4 wider).
const SUB_W: f32 = 20.0;
/// Check mark prefix the editors put on checked items.
pub const CHECK: &str = "✓ ";
/// Block icon prefix (v1's `MenuBlock.png` in the icon column, e.g. graph
/// lanes that hold data; [re:822910]).
pub const BLOCK: &str = "■ ";
/// Prefix of a disabled item (drawn at alpha 0x80, not selectable).
pub const DISABLED: char = '\u{2}';

/// `text` as a disabled item when `!enabled`.
pub fn item(text: impl Into<String>, enabled: bool) -> String {
    let t = text.into();
    if enabled { t } else { format!("{DISABLED}{t}") }
}

fn is_disabled(item: &str) -> bool {
    item.starts_with(DISABLED)
}

/// A sub menu item (the editors end its text with "▸").
pub fn is_sub(item: &str) -> bool {
    item.trim_end().ends_with('▸')
}

/// Whether the item carries the block icon.
fn has_block(item: &str) -> bool {
    item.strip_prefix(DISABLED).unwrap_or(item).starts_with(BLOCK)
}

/// The item's label without the check / block prefix or sub menu marker.
fn label(item: &str) -> &str {
    let item = item.strip_prefix(DISABLED).unwrap_or(item);
    let t = item.strip_prefix(CHECK).or_else(|| item.strip_prefix(BLOCK)).unwrap_or(item);
    t.trim_end().strip_suffix('▸').map(str::trim_end).unwrap_or(t)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    /// Path of the control that opened the menu.
    pub anchor: Vec<usize>,
    pub items: Vec<String>,
    pub checked: Option<usize>,
    /// Absolute position (logical px) and width.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub hover: Option<usize>,
    /// Attached menu (menus of popup buttons): only the bottom
    /// corners are rounded; popup menus round all four.
    pub attached: bool,
    /// The menus this one cascades from, outermost first ([re:4c1d6e]),
    /// each lit on the item whose sub menu is open. Empty for a menu
    /// opened by a control.
    pub parents: Vec<Menu>,
    /// The height there is for the menu (0: no limit), and how far the
    /// items are scrolled when they need more.
    pub room: f32,
    pub scroll: f32,
}

impl Menu {
    /// How deep this menu cascades: 0 for a menu opened by a control.
    pub fn level(&self) -> usize {
        self.parents.len()
    }

    /// The rectangle of this menu and the menus it cascades from.
    pub fn bounds(&self) -> RectF {
        let r = RectF::new(self.x, self.y, self.w, self.height());
        self.parents.iter().fold(r, |a, m| {
            let (x0, y0) = (a.x.min(m.x), a.y.min(m.y));
            let (x1, y1) = ((a.x + a.w).max(m.x + m.w), (a.y + a.h).max(m.y + m.height()));
            RectF::new(x0, y0, x1 - x0, y1 - y0)
        })
    }

    /// Whether item `i` opens a sub menu.
    pub fn opens_sub(&self, i: usize) -> bool {
        self.items.get(i).is_some_and(|t| is_sub(t))
    }

    /// The height on screen: all items, or the room there is for them.
    pub fn height(&self) -> f32 {
        if self.scrolls() { self.room } else { self.full_height() }
    }

    fn full_height(&self) -> f32 {
        if let Some(g) = self.grid() {
            return (g.rows as f32 * PITCH + 2.0).max(ITEM_H);
        }
        self.items.len() as f32 * ITEM_H
    }

    /// Whether the items need more than the room there is.
    pub fn scrolls(&self) -> bool {
        self.room > 0.0 && self.grid().is_none() && self.full_height() > self.room
    }

    /// Scroll to `to`, within the items; true when that moved them.
    pub fn scroll_to(&mut self, to: f32) -> bool {
        let max = if self.scrolls() { self.full_height() - self.room } else { 0.0 };
        let to = to.clamp(0.0, max);
        std::mem::replace(&mut self.scroll, to) != to
    }

    /// Scroll so that item `i` shows between the arrow rows.
    pub fn show_item(&mut self, i: usize) {
        let y = i as f32 * ITEM_H;
        if y - self.scroll + 2.0 * ITEM_H > self.height() {
            self.scroll_to(y + 2.0 * ITEM_H - self.height());
        }
    }

    /// The top of item `i` on screen.
    pub fn item_y(&self, i: usize) -> f32 {
        self.y + i as f32 * ITEM_H - self.scroll
    }

    /// The arrow rows shown over the items, at the top and the bottom: an
    /// end with more items behind it has one.
    fn arrows(&self) -> (bool, bool) {
        let scrolls = self.scrolls();
        (scrolls && self.scroll > 0.0, scrolls && self.scroll < self.full_height() - self.room)
    }

    /// The arrow row under (x, y): -1 at the top, 1 at the bottom.
    pub fn arrow_at(&self, x: f32, y: f32) -> Option<f32> {
        let (top, bottom) = self.arrows();
        if !self.contains(x, y) {
            None
        } else if top && y < self.y + ITEM_H {
            Some(-1.0)
        } else {
            (bottom && y >= self.y + self.height() - ITEM_H).then_some(1.0)
        }
    }

    fn grid(&self) -> Option<Grid> {
        self.items.first().and_then(|i| grid(i))
    }

    /// Cell `i`'s rectangle of a colour grid menu.
    fn cell(&self, i: usize, cols: usize) -> RectF {
        let (c, r) = ((i % cols) as f32, (i / cols) as f32);
        RectF::new(self.x + self.text_x() + 2.0 + c * PITCH, self.y + 2.0 + r * PITCH, CELL, CELL)
    }

    /// Whether any row is a check item (they share a 20 px icon column).
    fn has_checks(&self) -> bool {
        self.checked.is_some() || self.items.iter().any(|i| i.starts_with(CHECK) || has_block(i))
    }

    /// Left of the text column ([re:9f38a4]: icon at x = 2,
    /// text at icon width + 2).
    fn text_x(&self) -> f32 {
        icon_w(&self.items, self.has_checks()) + 2.0
    }

    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        if x < self.x || x >= self.x + self.w || y < self.y {
            return None;
        }
        if let Some(g) = self.grid() {
            // [re:353782].
            return (0..g.colours.len()).find(|&i| {
                let r = self.cell(i, g.cols);
                x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
            });
        }
        if self.scrolls() && (!self.contains(x, y) || self.arrow_at(x, y).is_some()) {
            return None;
        }
        let i = ((y - self.y + self.scroll) / ITEM_H) as usize;
        (i < self.items.len() && !self.items[i].is_empty() && !is_disabled(&self.items[i])).then_some(i)
    }

    /// Slider item `i`'s value for a pointer at `x`.
    pub fn slider_at(&self, i: usize, x: f32) -> Option<f32> {
        slider_value(self.items.get(i)?)?;
        let x0 = self.x + self.text_x();
        Some(((x - x0) / SLIDER_W).clamp(0.0, 1.0))
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.height()
    }

    /// [re:d71f90] and the items' highlight
    /// [re:3cd087] / icon / text [re:58bab5] /
    /// sub menu indicator [re:c0278b], [re:606f7b]
    /// [re:5d7174], [re:5954a7].
    pub fn draw(&self, styles: &StyleSheet, p: &mut Painter) {
        for m in &self.parents {
            m.draw(styles, p);
        }
        let fill = styles.colour(MENU_STYLE, "colFill", Colour::WHITE);
        let border = styles.colour(MENU_STYLE, "colBorder", Colour::BLACK);
        let hl = styles.colour(MENU_STYLE, "colAltFill", Colour::rgba(0, 228, 161, 255));
        let text = styles.colour(MENU_STYLE, "colText", Colour::BLACK);
        let divider = styles.colour(MENU_STYLE, "colDivider", border);
        let arrow = styles.colour(MENU_STYLE, "colSubMenuArrow", border);
        let radius = styles.float(MENU_STYLE, "realCornerRounding", 3.0);
        let font = styles.font(MENU_STYLE);
        let corners = if self.attached { [false, false, true, true] } else { [true; 4] };
        let r = RectF::new(self.x, self.y, self.w, self.height());
        // Shadow ([re:56990f] from the style's optDrawShadow).
        if styles.bool(MENU_STYLE, "optDrawShadow", false) {
            p.fill_rounded(RectF::new(r.x + 2.0, r.y + 3.0, r.w, r.h), radius, corners, Colour::rgba(0, 0, 0, 60));
        }
        p.fill_rounded(r, radius, corners, fill);
        if let Some(g) = self.grid() {
            // [re:43441c]: the colour (a red
            // cross when transparent), a black frame, the hovered cell
            // under white at alpha 0x78.
            for (i, c) in g.colours.iter().enumerate() {
                let cr = self.cell(i, g.cols);
                match c {
                    Some(c) => p.fill_rect(cr, *c),
                    None => {
                        let red = Colour::rgba(255, 0, 0, 255);
                        p.line(cr.x, cr.y, cr.x + cr.w - 1.0, cr.y + cr.h - 1.0, red, 1.0);
                        p.line(cr.x, cr.y + cr.h - 1.0, cr.x + cr.w - 1.0, cr.y, red, 1.0);
                    }
                }
                p.stroke_rect(cr.inset(0.5), Colour::BLACK, 1.0);
                if self.hover == Some(i) {
                    p.fill_rect(cr, Colour::rgba(255, 255, 255, 0x78));
                }
            }
            p.stroke_rounded(r.inset(0.5), radius, corners, border, 1.0);
            return;
        }
        let tx = self.text_x();
        let sub_x = self.w - (SUB_W + 4.0);
        // The items scrolled by: only those between the arrow rows.
        let (top, bottom) = self.arrows();
        let (y0, y1) = (r.y + if top { ITEM_H } else { 0.0 }, r.y + r.h - if bottom { ITEM_H } else { 0.0 });
        let clip = self.scrolls().then(|| p.push_clip((r.x + p.tx).floor() as i32, (y0 + p.ty).round() as i32, r.w.ceil() as i32 + 1, (y1 - y0).round() as i32));
        for (i, item) in self.items.iter().enumerate() {
            let y = self.item_y(i);
            if clip.is_some() && (y + ITEM_H <= y0 || y >= y1) {
                continue;
            }
            if item.is_empty() {
                // Divider: (2, h/2) → (w − 4, h/2).
                let my = (y + ITEM_H / 2.0).floor() + 0.5;
                p.line(self.x + 2.0, my, self.x + self.w - 4.0, my, divider, 1.0);
                continue;
            }
            if let Some(v) = slider_value(item) {
                // `SliderStyle`: track colFill, value colAltFill.
                let st = "SliderStyle";
                let r = RectF::new(self.x + tx, y + (ITEM_H - SLIDER_H) / 2.0, SLIDER_W, SLIDER_H);
                p.fill_rounded(r, 3.0, [true; 4], styles.colour(st, "colFill", border));
                p.fill_rounded(RectF::new(r.x, r.y, r.w * v, r.h), 3.0, [true; 4], styles.colour(st, "colAltFill", hl));
                continue;
            }
            let lit = self.hover == Some(i);
            if lit {
                // Gradient from the highlight lightened 0.5 at (w/2, −2h) to
                // the highlight at (w/2, h), then a 1 px frame.
                let row = RectF::new(self.x, y, self.w, ITEM_H);
                let light = hl.lighten(0.5);
                let steps = ITEM_H as usize;
                for k in 0..steps {
                    let t = (2.0 * ITEM_H + k as f32 + 0.5) / (3.0 * ITEM_H);
                    p.fill_rect(RectF::new(row.x, row.y + k as f32, row.w, 1.0), mix(light, hl, t));
                }
                p.stroke_rect(row.inset(0.5), hl, 1.0);
            }
            if item.starts_with(CHECK) || self.checked == Some(i) {
                // Two 3 px strokes in the text colour.
                let (ix, iy) = (self.x + 2.0 + ((CHECK_W - 12.0) / 2.0).floor(), y + ((ITEM_H - 12.0) / 2.0).floor());
                p.line(ix + 1.0, iy + 5.0, ix + 5.0, iy + 10.0, text, 3.0);
                p.line(ix + 4.0, iy + 10.0, ix + 11.0, iy + 1.0, text, 3.0);
            } else if has_block(item) {
                // An 8 × 8 block in the text colour, centred in the icon column.
                let (ix, iy) = (self.x + 2.0 + ((CHECK_W - 8.0) / 2.0).floor(), y + ((ITEM_H - 8.0) / 2.0).floor());
                p.fill_rect(RectF::new(ix, iy, 8.0, 8.0), text);
            }
            if let Some(steps) = pattern_steps(item) {
                // [re:7b2e94]: the boxes in the border colour, on steps
                // filled inside; vertically centred in the icon column.
                let c = crate::colour::standard("StandardControlBorder");
                let (ix, iy) = (self.x + 2.0, y + ((ITEM_H - STEP_H) / 2.0).floor());
                for (k, on) in steps.iter().enumerate() {
                    let bx = ix + k as f32 * STEP_PITCH;
                    p.stroke_rect(RectF::new(bx, iy, STEP_W, STEP_H).inset(0.5), c, 1.0);
                    if *on {
                        p.fill_rect(RectF::new(bx + 2.0, iy + 2.0, 7.0, 4.0), c);
                    }
                }
                continue;
            }
            let tw = (sub_x - tx - 2.0).max(0.0);
            // Text colour: alpha 0x80 when disabled.
            let tc = if is_disabled(item) { text.with_alpha(text.f_alpha() * 128.0 / 255.0) } else { text };
            p.text(RectF::new(self.x + tx + 2.0, y, tw, ITEM_H), label(item), tc, &font, HAlign::Left, VAlign::Center);
            if is_sub(item) {
                // Triangle (x + 4, 4), (x + w − 8, h/2), (x + 4, h − 4).
                let ax = self.x + sub_x;
                let col = if lit { text } else { arrow };
                p.fill_polygon(&[(ax + 4.0, y + 4.0), (ax + SUB_W + 4.0 - 8.0, y + ITEM_H / 2.0), (ax + 4.0, y + ITEM_H - 4.0)], col);
            }
        }
        if let Some(c) = clip {
            p.pop_clip(c);
        }
        let cx = (r.x + r.w / 2.0).floor();
        for (shown, y, up) in [(top, r.y, true), (bottom, r.y + r.h - ITEM_H, false)] {
            if shown {
                let (tip, base) = if up { (y + 6.0, y + 14.0) } else { (y + 14.0, y + 6.0) };
                p.fill_polygon(&[(cx - 7.0, base), (cx + 7.0, base), (cx, tip)], arrow);
            }
        }
        p.stroke_rounded(r.inset(0.5), radius, corners, border, 1.0);
    }
}

/// Width needed for `items` in the menu font: icon column (20 when any item
/// is a check item or `checked` marks one) + text column (widest text + 10)
/// + sub menu column (24 when any item has a sub menu), at least `min`.
pub fn menu_width(styles: &StyleSheet, fonts: &mut crate::text::Fonts, items: &[String], checked: Option<usize>, min: f32) -> f32 {
    if let Some(g) = items.first().and_then(|i| grid(i)) {
        return (g.cols as f32 * PITCH + 6.0 + 4.0).max(min.min(g.cols as f32 * PITCH + 10.0));
    }
    let font = styles.font(MENU_STYLE);
    let checks = checked.is_some() || items.iter().any(|i| i.starts_with(CHECK) || has_block(i));
    let text = items
        .iter()
        .map(|s| {
            if slider_value(s).is_some() {
                SLIDER_W
            } else if s.is_empty() {
                0.0
            } else if pattern_steps(s).is_some() {
                // No text: the column's 10.
                10.0
            } else {
                fonts.measure(&font, label(s)).0 + 10.0
            }
        })
        .fold(0.0, f32::max);
    let sub = if items.iter().any(|s| is_sub(s)) { SUB_W + 4.0 } else { 0.0 };
    (icon_w(items, checks) + text + sub + 2.0).max(min)
}

/// The icon column: the widest picture, or 20 for check items
/// ([re:9f38a4]: the widest icon).
fn icon_w(items: &[String], checks: bool) -> f32 {
    items.iter().map(|i| picture_w(i)).fold(if checks { CHECK_W } else { 0.0 }, f32::max)
}

/// What an application keeps for each open level of a menu with sub
/// menus ([re:4c1d6e]): the item actions of a menu go to its sub menu's
/// state when the sub menu opens, and come back for a pick in a menu the
/// sub menu cascades from.
#[derive(Clone, Debug)]
pub struct Cascade<T>(Vec<Option<T>>);

impl<T> Default for Cascade<T> {
    fn default() -> Self {
        Cascade(Vec::new())
    }
}

impl<T: Clone> Cascade<T> {
    /// The state for the menu of the pick just reported: `current` (the
    /// innermost menu's) or, for a pick in a menu a sub menu cascades from,
    /// the state kept for that menu (none when another part of the
    /// application opened that menu). It is kept for the sub menu the pick
    /// may open.
    pub fn pick(&mut self, app: &crate::app::App, current: Option<T>) -> Option<T> {
        let (level, deepest) = app.menu_picked();
        let s = if level < deepest { self.0.get(level).cloned().flatten() } else { current };
        self.0.truncate(level);
        self.0.resize(level, None);
        self.0.push(s.clone());
        s
    }
}

fn mix(a: Colour, b: Colour, t: f32) -> Colour {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Colour::rgba(l(a.r, b.r), l(a.g, b.g), l(a.b, b.b), l(a.a, b.a))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [re:7b2e94]: a pattern picture item is its step boxes only: 11 per
    /// step in the icon column (+ 2), the text column's 10, boxes every
    /// 10 px stroked in the border colour, on steps filled 7 × 4 inside.
    #[test]
    fn pattern_pictures() {
        let steps = [true, false, false, true];
        let item = pattern_item(&steps);
        assert_eq!(pattern_steps(&item).as_deref(), Some(&steps[..]));
        assert_eq!(pattern_steps("Sine"), None);
        let styles = StyleSheet::new();
        let mut fonts = crate::text::Fonts::new(std::path::Path::new("/nonexistent"));
        let items = vec![item.clone(), pattern_item(&[true; 2])];
        let w = menu_width(&styles, &mut fonts, &items, None, 0.0);
        assert_eq!(w, 44.0 + 10.0 + 2.0);
        let m = Menu { items, w, ..Menu::default() };
        assert_eq!(m.item_at(20.0, 10.0), Some(0));
        let mut pm = tiny_skia::Pixmap::new(w as u32, 40).unwrap();
        let mut p = Painter::new(&mut pm, &mut fonts, 1.0);
        m.draw(&styles, &mut p);
        drop(p);
        let px = |x: u32, y: u32| {
            let c = pm.pixel(x, y).unwrap().demultiply();
            (c.red(), c.green(), c.blue())
        };
        let b = crate::colour::standard("StandardControlBorder");
        let border = (b.r, b.g, b.b);
        let fill = styles.colour(MENU_STYLE, "colFill", Colour::WHITE);
        let fill = (fill.r, fill.g, fill.b);
        // Row 0's boxes at (2, 6): frames, step 0 on, step 1 off.
        assert_eq!(px(2, 8), border, "step 0's left edge");
        assert_eq!(px(5, 9), border, "step 0 filled");
        assert_eq!(px(15, 9), fill, "step 1 empty");
        assert_eq!(px(12, 6), border, "step 1's top edge");
        assert_eq!(px(35, 9), border, "step 3 filled");
    }

    #[test]
    fn colour_grid_cells() {
        let mut colours = vec![None];
        colours.extend((1..64).map(|i| Some(Colour::rgba(i * 4, 0, 0, 255))));
        let item = colour_grid(&colours, 8);
        let m = Menu { anchor: vec![], items: vec![item], checked: None, x: 100.0, y: 50.0, w: 122.0, hover: None, attached: false, ..Menu::default() };
        // 8 rows of 14 px + 2.
        assert_eq!(m.height(), 114.0);
        // Cell 0 at (x + 4, y + 2), 12 × 12, every 14 px.
        assert_eq!(m.item_at(105.0, 53.0), Some(0));
        assert_eq!(m.item_at(105.0 + 14.0 * 3.0, 53.0 + 14.0 * 2.0), Some(19));
        assert_eq!(m.item_at(104.0 + 12.5, 53.0), None);
        let g = grid(&m.items[0]).unwrap();
        assert_eq!((g.cols, g.rows, g.colours.len()), (8, 8, 64));
        assert_eq!(g.colours[0], None);
        assert_eq!(g.colours[2], Some(Colour::rgba(8, 0, 0, 255)));
    }
}
