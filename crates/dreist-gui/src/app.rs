//! Windowless GUI state: the control tree, hit testing and the stock
//! controls' mouse behaviour ([re:8638cc]
//! [re:0a434b]/[re:c53c76], knob/slider dragging). Editor panels observe the
//! returned [`UiEvent`]s.

use crate::ctrl::{Ctrl, Rect};
use crate::skin::Skin;
use crate::text::Fonts;

#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    /// A button was clicked (`on` is the new state for latching buttons).
    Clicked { path: Vec<usize>, name: String, id: i32, on: bool },
    /// A knob or slider moved to `value` (0..1). A transmod control's
    /// base edit has `dragPart="primary"` on the control; with `dragEnd`
    /// as well (an option-drag, [`App::v2_controls`]) the modulation end
    /// stayed, and the control's value holds the new depth as
    /// `(depth + 1) / 2`: both changed in this one event.
    ValueChanged { path: Vec<usize>, name: String, id: i32, value: f32 },
    /// A text box edit was committed (Enter or focus loss).
    TextCommitted { path: Vec<usize>, name: String, text: String },
    /// Mouse wheel over a custom control: `dy` the dominant axis in lines
    /// (positive = up), `dx` the sideways part of a sideways swipe or a
    /// shift + wheel in lines (positive = towards the left end, as `dy` up
    /// is towards the top), else 0.
    Wheel { path: Vec<usize>, overload: String, dy: f32, dx: f32 },
    /// A popup menu item was chosen.
    MenuSelected { anchor: Vec<usize>, name: String, index: usize },
    /// A keyboard shortcut while no text box is being edited: "c", "v",
    /// "x", "a", "d" with cmd, or "delete", "left", "right", "up", "down".
    Shortcut { key: String, cmd: bool, shift: bool, alt: bool, ctrl: bool },
    /// Right click on a stock interactive control.
    RightClicked { path: Vec<usize>, name: String },
    /// Left button went down on a stock interactive control (before any
    /// change it causes).
    Pressed { path: Vec<usize>, name: String },
    /// Mouse on a custom control (non-empty `overload`): position local to it.
    Mouse { path: Vec<usize>, overload: String, kind: MouseKind, x: f32, y: f32 },
    /// A second left press on the same control within the double-click
    /// time (event 8 for stock controls), after
    /// that press's own events.
    DoubleClicked { path: Vec<usize>, name: String },
    /// A left drag that started on control `from` (custom or stock) ended
    /// over a different control: `to` is the full hit path under the
    /// pointer (deepest last), `x`/`y` in root coordinates
    /// ([re:4dff70] → the target's drop handler).
    Dropped { from: Vec<usize>, to: Vec<usize>, x: f32, y: f32 },
    /// A drag from `from` (past the threshold) is over `to` (full hit path),
    /// for drop-target feedback and drag cursors.
    DragOver { from: Vec<usize>, to: Vec<usize>, x: f32, y: f32 },
    /// The pointer moved over a custom control with no button held
    /// (a mouse move without a press), position local to it.
    Hover { path: Vec<usize>, overload: String, x: f32, y: f32 },
    /// The pointer entered another interactive control (or left them all):
    /// the [re:944095] 0x80 / 0x100 enter / leave listeners.
    HoverChanged { path: Option<Vec<usize>> },
    /// After each pointer move, press or wheel: the owner shows the
    /// tooltip of the control at `path` (or a parent) with
    /// [`App::set_tooltip`], or hides it ([re:038e5e]).
    ToolTip { path: Vec<usize> },
    /// A menu slider item ([re:2b6ca2]) was set to `value`;
    /// the menu stays open.
    MenuSlider { anchor: Vec<usize>, index: usize, value: f32 },
    /// A [re:6b287b] starts (`end` false) or finishes folding
    /// (`iconic`) or unfolding: the collapse / expand start and end
    /// notifications.
    Collapse { path: Vec<usize>, iconic: bool, end: bool },
    /// A rect animation started with [`App::animate_rect`] finished.
    Animated { path: Vec<usize>, tag: u32 },
    /// Files dragged in from outside (Finder) over `to`; `dropped` on
    /// release ([re:f27b3f] `draggingUpdated:` /
    /// `performDragOperation:` → [re:deab1e]).
    Files { to: Vec<usize>, files: Vec<std::path::PathBuf>, x: f32, y: f32, dropped: bool },
    /// A drag from `from` left the window ([re:be4a8a]):
    /// the editor may put files in [`App::drag_out`] to hand the drag to
    /// the OS.
    DragOut { from: Vec<usize> },
    /// A [re:e58107]'s bar moved to `pos` (dragged or animated);
    /// `end` when the drag or animation finished (the original then writes
    /// the position under `strAutoSaveName`).
    Split { path: Vec<usize>, pos: i32, end: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Down,
    RightDown,
    Drag,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
}

/// Paths of named controls for panels that look the same names up on every
/// sync: the first control called `name` under a scope (as
/// [`Ctrl::path_of`] finds it), remembered and found again when the
/// control at the remembered path is gone or renamed.
#[derive(Debug, Default)]
pub struct PathCache(std::cell::RefCell<std::collections::HashMap<&'static str, Vec<usize>>>);

impl PathCache {
    /// The path of `name` under the control at `scope`.
    pub fn path_in(&self, app: &App, scope: &[usize], name: &'static str) -> Option<Vec<usize>> {
        let mut paths = self.0.borrow_mut();
        if let Some(p) = paths.get(name).filter(|p| p.starts_with(scope) && app.ctrl(p).is_some_and(|c| c.name == name)) {
            return Some(p.clone());
        }
        let p = [scope, &app.ctrl(scope)?.path_of(name)?].concat();
        paths.insert(name, p.clone());
        Some(p)
    }

    /// The first control called `name` in the whole tree.
    pub fn ctrl_mut<'a>(&self, app: &'a mut App, name: &'static str) -> Option<&'a mut Ctrl> {
        let p = self.path_in(app, &[], name)?;
        app.ctrl_mut(&p)
    }
}

pub struct App {
    pub skin: Skin,
    pub root: Ctrl,
    pub fonts: Fonts,
    /// The whole window needs drawing.
    pub dirty: bool,
    /// What the last [`App::render_frame_with`] changed in its frame (root
    /// coordinates); `None` when it drew the whole frame.
    pub frame_damage: Option<Vec<crate::ctrl::Rect>>,
    /// The share of a core this window's frames took over the last second
    /// (set by the window; `None` before the first second or without one).
    pub ui_load: Option<f32>,
    /// Rectangles (root coordinates) that need drawing when `dirty` is
    /// not set: continuous updates (meters) repaint only their controls.
    damage: Vec<crate::ctrl::Rect>,
    /// The last frame and its scale, updated in place for damage.
    frame: Option<(f32, tiny_skia::Pixmap)>,
    /// Where the last full frame's custom drawing went (root coordinates).
    custom_rects: Vec<crate::ctrl::Rect>,
    /// The custom-drawn controls of the last full frame (paths) with the
    /// fingerprint of their drawing as the frame shows it
    /// ([`crate::render::replay_custom`]; `None`: unknown).
    custom_marks: Vec<(Vec<usize>, Option<u64>)>,
    /// Controls in the last [`App::marks`] (its vector's size next time).
    marks_len: std::cell::Cell<usize>,
    hover: Option<Vec<usize>>,
    pressed: Option<(Vec<usize>, f32, f32, f32)>,
    custom_pressed: Option<Vec<usize>>,
    /// Custom control under a right-button press (right drags erase in the
    /// pattern grid): moves send `Drag`, the release `Up`.
    custom_right: Option<Vec<usize>>,
    pub menu: Option<crate::menu::Menu>,
    /// The text box being edited.
    editing: Option<crate::edit::Edit>,
    /// A press in the edited box is held: moves extend the selection.
    edit_drag: bool,
    mouse: (f32, f32),
    /// Keyboard modifiers held during the last input event.
    pub mods: Mods,
    /// UI scale (`LastEditorScaleFactor` / 100): window size, drawing and
    /// mouse coordinates are multiplied by it.
    pub ui_scale: f32,
    /// Last left press (control, time) for double clicks.
    last_press: Option<(Vec<usize>, std::time::Instant)>,
    /// Where the current left press started (for drag and drop).
    press_at: (f32, f32),
    /// The current press travelled past the drag threshold.
    pub dragging: bool,
    /// Files for an OS drag out of the window ([re:6367bf]),
    /// taken by the window.
    pub drag_out: Option<Vec<std::path::PathBuf>>,
    /// Keys the plugin host passes to the editor instead of its window
    /// (taken by the window each frame).
    pub host_keys: std::sync::Arc<crate::hostkeys::HostKeys>,
    /// The overloads of the lists that take the arrow keys, Return and
    /// Backspace once they are pressed ([`App::list_keys`]).
    pub key_lists: &'static [&'static str],
    list_pressed: bool,
    /// The current drag already left the window.
    drag_left: bool,
    /// Menu slider item being dragged.
    menu_slider: Option<usize>,
    /// The left button is down (after the ctrl-click remap).
    left_held: bool,
    /// [`App::v2_controls`]: the item of the open menu the held left
    /// press went down on ([re:9c68e5]), as (menu level, item).
    menu_press: Option<(usize, usize)>,
    /// The sub menu item of the open menu whose pick was just reported:
    /// the next menu opened cascades from it ([re:4c1d6e]).
    cascade: Option<usize>,
    /// The level of the menu the last reported pick came from, and the
    /// level of the menu the application opened last (the one its menu
    /// state is for).
    picked_level: (usize, usize),
    /// The level of the menu the application opened last.
    opened_level: usize,
    /// [`App::v2_controls`]: the open menu appeared during the held left
    /// press that started here (a popup button opens on the press,
    /// [re:e72b4d]): releasing over an item after dragging picks it.
    menu_drag_from: Option<(f32, f32)>,
    /// The UI scale changed: the window should resize to size × scale.
    pub resize_request: bool,
    /// Shift alone turns knobs ten times slower while dragging (the
    /// original v1's fine mode: 2000 px a turn, [re:427435]). Off by default.
    pub fine_drag: bool,
    /// Ctrl + left button acts as the right button (the original v1's
    /// one-button-mouse remap, [re:ac4dad]). Off by default.
    pub ctrl_click_right: bool,
    /// The current press is a remapped ctrl-click.
    ctrl_press: bool,
    /// The second-generation stock controls ([`crate::v2ctl`]): relative
    /// knob drags with shift for fine, sliders that jump to a press off
    /// their thumb, transmod knob wheel steps and depth snapping, value
    /// boxes dragged unless `optCanBeDragged="false"`, a double click
    /// on a knob or slider that does not start a drag ([re:9e4f27]: the
    /// second press goes only to the double-click handler), option-drags
    /// of a modulated transmod control's base that keep the modulation
    /// end ([re:081d3e]), and menu items picked on release
    /// ([re:9c68e5]). Off by default.
    pub v2_controls: bool,
    /// Modifiers at the press (or the last re-anchoring) of a drag.
    press_mods: Mods,
    /// A transmod knob the last wheel step edited the base of (its
    /// `dragPart` is cleared at the next input event).
    wheel_part: Option<Vec<usize>>,
    /// Tempo box taps ([re:71d2a8]).
    tap: crate::v2ctl::TapTempo,
    /// Running collapse panel folds.
    folds: Vec<crate::collapse::Anim>,
    /// The cursor the window should show ([re:752b0e]); reset to
    /// the arrow on each move without a press, handlers set others.
    pub cursor: crate::cursor::Cursor,
    /// Splitter bar drag: panel, position at the press.
    split_drag: Option<(Vec<usize>, i32)>,
    /// Running splitter animations.
    splits: Vec<crate::splitter::Anim>,
    /// Window sizer drag: the anchor point in window pixels.
    sizer_drag: Option<(f32, f32)>,
    /// The shown tooltip ([re:403a0f]).
    pub tooltip: Option<crate::tooltip::Tip>,
    /// The menu the last frame shows: a change (opened, closed, hovered)
    /// repaints only the menu's rectangles.
    menu_drawn: Option<crate::menu::Menu>,
    /// When [`App::animate`] last ran, for the menus' arrow rows.
    menu_tick: Option<std::time::Instant>,
    /// The last frame's pixels under the open menu without it (scale,
    /// root-coordinate rectangle, pixels): a hover redraws the menu over
    /// them instead of the controls beneath.
    menu_under: Option<(f32, crate::ctrl::Rect, tiny_skia::Pixmap)>,
    /// Where sliding controls were and went since the last frame (path,
    /// root coordinates).
    slid: Vec<(Vec<usize>, crate::ctrl::Rect)>,
    /// The frame without the sliding control (its path, the scale), kept
    /// while nothing else changes: each step of the slide copies these
    /// pixels back and draws only the control over them.
    slide_under: Option<(Vec<usize>, f32, tiny_skia::Pixmap)>,
}

/// Editor open → [re:680872].
pub const MIN_WINDOW: (i32, i32) = (1150, 650);

/// Pixels the pointer must travel before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 4.0;

/// Double-click interval.
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// Modifier keys ([re:4a79c9] event modifier flags).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub cmd: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// Pixels of vertical drag for a full knob turn (`realMacroValueScalar`
/// default 200).
const DRAG_RANGE: f32 = 200.0;

impl App {
    pub fn new(skin: Skin, root: Ctrl) -> App {
        let fonts = Fonts::new(&skin.font_dir());
        App {
            skin,
            root,
            fonts,
            dirty: true,
            frame_damage: None,
            ui_load: None,
            damage: Vec::new(),
            frame: None,
            custom_rects: Vec::new(),
            custom_marks: Vec::new(),
            marks_len: std::cell::Cell::new(0),
            hover: None,
            pressed: None,
            custom_pressed: None,
            custom_right: None,
            menu: None,
            editing: None,
            edit_drag: false,
            mouse: (0.0, 0.0),
            mods: Mods::default(),
            ui_scale: 1.0,
            last_press: None,
            press_at: (0.0, 0.0),
            dragging: false,
            drag_out: None,
            host_keys: Default::default(),
            key_lists: &[],
            list_pressed: false,
            drag_left: false,
            menu_slider: None,
            left_held: false,
            menu_press: None,
            cascade: None,
            picked_level: (0, 0),
            opened_level: 0,
            menu_drag_from: None,
            folds: Vec::new(),
            resize_request: false,
            fine_drag: false,
            ctrl_click_right: false,
            ctrl_press: false,
            v2_controls: false,
            press_mods: Mods::default(),
            wheel_part: None,
            tap: crate::v2ctl::TapTempo::default(),
            cursor: crate::cursor::Cursor::Arrow,
            split_drag: None,
            splits: Vec::new(),
            sizer_drag: None,
            tooltip: None,
            menu_drawn: None,
            menu_tick: None,
            menu_under: None,
            slid: Vec::new(),
            slide_under: None,
        }
    }

    /// [re:b82852]: a 15×15
    /// [re:12632f] "WindowSizer" in the bottom right corner (z-order
    /// 999), kept there as the root resizes.
    pub fn set_has_window_sizer(&mut self) {
        if self.root.children.iter().any(|c| c.class == "CtrlWindowSizer") {
            return;
        }
        use crate::ctrl::Anchor;
        let (w, h) = (self.root.rect.w, self.root.rect.h);
        let mut c = Ctrl { class: "CtrlWindowSizer".into(), name: "WindowSizer".into(), rect: Rect::new(w - 15, h - 15, 15, 15), zorder: 999, visible: true, enabled: true, ..Ctrl::default() };
        c.anchors = [(Anchor::FixedFar, 15.0), (Anchor::FixedFar, 15.0), (Anchor::FixedFar, 15.0), (Anchor::FixedFar, 15.0)];
        self.root.children.push(c);
    }

    pub fn size(&self) -> (i32, i32) {
        (self.root.rect.w, self.root.rect.h)
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        let r = self.root.rect;
        if (r.w, r.h) != (w, h) {
            self.root.set_rect(Rect::new(r.x, r.y, w, h));
            self.dirty = true;
        }
    }

    pub fn ctrl(&self, path: &[usize]) -> Option<&Ctrl> {
        let mut c = &self.root;
        for &i in path {
            c = c.children.get(i)?;
        }
        Some(c)
    }

    /// Switch the style theme ([re:cac947]): the skin's
    /// stylesheets reload and everything repaints. False when it fails to
    /// load (the current theme stays).
    pub fn set_theme(&mut self, theme: &str) -> bool {
        match Skin::load(&self.skin.dir, theme) {
            Ok(s) => {
                self.skin = s;
                self.frame = None;
                self.dirty = true;
                true
            }
            Err(_) => false,
        }
    }

    /// The control and all its parents shown.
    pub fn shown(&self, path: &[usize]) -> bool {
        let mut c = &self.root;
        for &i in path {
            match c.children.get(i) {
                Some(k) if k.visible => c = k,
                _ => return false,
            }
        }
        c.visible
    }

    pub fn ctrl_mut(&mut self, path: &[usize]) -> Option<&mut Ctrl> {
        let mut c = &mut self.root;
        for &i in path {
            c = c.children.get_mut(i)?;
        }
        Some(c)
    }

    /// The control a tooltip is asked of: the pressed (captured) control
    /// while a button is held, else the deepest one under the pointer.
    pub fn tooltip_target(&self) -> Vec<usize> {
        if let Some(p) = self.custom_pressed.clone().or_else(|| self.pressed.as_ref().map(|p| p.0.clone())) {
            return p;
        }
        let (x, y) = self.mouse;
        self.hit(x, y)
    }

    /// Show `text` against the control at `anchor` ([re:c62b0b]
    /// , immediate); empty or blank text hides it.
    pub fn set_tooltip(&mut self, anchor: &[usize], text: &str, pos: crate::tooltip::Pos) {
        let a = self.abs_rect(anchor);
        self.set_tooltip_at(a, text, pos);
    }

    /// The delayed form (not immediate, e.g. the browser
    /// path buttons on mouse enter): shown after 50 ticks of the pointer
    /// staying within 4 px.
    pub fn set_tooltip_delayed(&mut self, a: crate::ctrl::Rect, text: &str, pos: crate::tooltip::Pos) {
        let now = std::time::Instant::now();
        let mouse = self.mouse;
        if let Some(t) = self.tooltip.as_mut().filter(|t| t.text == text) {
            if let Some((at, m)) = &mut t.pending {
                if ((mouse.0 - m.0).powi(2) + (mouse.1 - m.1).powi(2)).sqrt() > 4.0 {
                    *at = now + crate::tooltip::SHOW_DELAY;
                    *m = mouse;
                    t.hide_at = *at + crate::tooltip::AUTO_HIDE;
                }
            }
            return;
        }
        self.set_tooltip_at(a, text, pos);
        if let Some(t) = self.tooltip.as_mut().filter(|t| t.text == text) {
            t.pending = Some((now + crate::tooltip::SHOW_DELAY, mouse));
            t.hide_at = now + crate::tooltip::SHOW_DELAY + crate::tooltip::AUTO_HIDE;
        }
    }

    /// As [`App::set_tooltip`] against rectangle `a` (root coordinates;
    /// the providers' rect offsets).
    pub fn set_tooltip_at(&mut self, a: crate::ctrl::Rect, text: &str, pos: crate::tooltip::Pos) {
        if text.trim().is_empty() || self.menu.is_some() {
            self.hide_tooltip();
            return;
        }
        if self.tooltip.as_ref().is_some_and(|t| t.text == text) {
            return;
        }
        let rect = crate::tooltip::layout(&mut self.fonts, &self.skin.styles, text, a, pos, (self.root.rect.w, self.root.rect.h));
        let tip = crate::tooltip::Tip { text: text.to_string(), rect, pos, hide_at: std::time::Instant::now() + crate::tooltip::AUTO_HIDE, pending: None };
        self.hide_tooltip();
        self.invalidate_rect(tip.damage());
        self.tooltip = Some(tip);
    }

    /// [re:053951].
    pub fn hide_tooltip(&mut self) {
        if let Some(t) = self.tooltip.take() {
            self.invalidate_rect(t.damage());
        }
    }

    /// [re:c33e1a] (left button up).
    pub fn hide_tooltip_delayed(&mut self) {
        match &mut self.tooltip {
            Some(t) if t.pos == crate::tooltip::Pos::Middle => self.hide_tooltip(),
            Some(t) => t.hide_at = std::time::Instant::now() + crate::tooltip::DELAYED_HIDE,
            None => {}
        }
    }

    /// The pointer left the window.
    pub fn mouse_left(&mut self) {
        self.hide_tooltip();
    }

    /// Deepest visible control under (x, y) in root coordinates, topmost
    /// (highest zorder, last drawn) first.
    pub fn hit(&self, x: f32, y: f32) -> Vec<usize> {
        fn rec(c: &Ctrl, x: i32, y: i32, path: &mut Vec<usize>) -> bool {
            let mut order: Vec<usize> = (0..c.children.len()).collect();
            order.sort_by_key(|&i| c.children[i].zorder);
            for &i in order.iter().rev() {
                let ch = &c.children[i];
                if ch.visible && !ch.passive && ch.rect.contains(x, y) {
                    path.push(i);
                    rec(ch, x - ch.rect.x, y - ch.rect.y, path);
                    return true;
                }
            }
            false
        }
        let mut path = Vec::new();
        let (rx, ry) = (x as i32 - self.root.rect.x, y as i32 - self.root.rect.y);
        rec(&self.root, rx, ry, &mut path);
        path
    }

    /// The nearest interactive control on `path` (innermost first).
    fn interactive(&self, path: &[usize]) -> Option<Vec<usize>> {
        (0..=path.len()).rev().map(|n| &path[..n]).find(|p| self.ctrl(p).is_some_and(|c| stock_interactive(&c.class) && c.enabled)).map(<[usize]>::to_vec)
    }

    /// Absolute origin of the control at `path` (a stale path stops at
    /// its last existing control).
    pub fn origin(&self, path: &[usize]) -> (i32, i32) {
        let mut c = &self.root;
        let (mut x, mut y) = (c.rect.x, c.rect.y);
        for &i in path {
            let Some(k) = c.children.get(i) else { break };
            c = k;
            x += c.rect.x;
            y += c.rect.y;
        }
        (x, y)
    }

    /// The nearest control on `path` with an `overload` class.
    fn custom(&self, path: &[usize]) -> Option<Vec<usize>> {
        (0..=path.len()).rev().map(|n| &path[..n]).find(|p| self.ctrl(p).is_some_and(|c| !c.overload.is_empty() && c.enabled)).map(<[usize]>::to_vec)
    }

    fn custom_event(&self, path: Vec<usize>, kind: MouseKind) -> UiEvent {
        let (ox, oy) = self.origin(&path);
        let overload = self.ctrl(&path).map(|c| c.overload.clone()).unwrap_or_default();
        UiEvent::Mouse { path, overload, kind, x: self.mouse.0 - ox as f32, y: self.mouse.1 - oy as f32 }
    }

    /// Open a popup menu under the control at `anchor`, at least as wide
    /// ([re:0e12f0]: the caller's width). A large area (a grid, a list, a
    /// song or mixer body) is no button to hang a menu under: its menus
    /// open at the pointer, sized to their items (see [`menu_at_pointer`]).
    pub fn open_menu(&mut self, anchor: &[usize], items: Vec<String>, checked: Option<usize>) {
        if self.ctrl(anchor).is_some_and(menu_at_pointer) {
            return self.open_menu_at_pointer(anchor, items, checked);
        }
        let (ax, ay) = self.origin(anchor);
        let (aw, ah) = self.ctrl(anchor).map(|c| (c.rect.w, c.rect.h)).unwrap_or((100, 20));
        self.open_menu_in(anchor, items, checked, Rect::new(ax, ay, aw, ah));
    }

    /// Open a popup menu for `anchor` at the pointer (a click inside a
    /// large area such as a grid): sized to its items, not to the area.
    pub fn open_menu_at_pointer(&mut self, anchor: &[usize], items: Vec<String>, checked: Option<usize>) {
        let (x, y) = (self.mouse.0.round() as i32, self.mouse.1.round() as i32);
        self.open_menu_in(anchor, items, checked, Rect::new(x, y, 0, 0));
    }

    /// A menu below `under` (window coordinates), at least as wide.
    fn open_menu_in(&mut self, anchor: &[usize], items: Vec<String>, checked: Option<usize>, under: Rect) {
        self.hide_tooltip();
        if let (Some(i), Some(parent)) = (self.cascade.take(), self.menu.take()) {
            return self.open_cascade(parent, i, anchor, items, checked);
        }
        let (ax, ay, aw, ah) = (under.x, under.y, under.w, under.h);
        let w = crate::menu::menu_width(&self.skin.styles, &mut self.fonts, &items, checked, aw as f32);
        let attached = self.ctrl(anchor).is_some_and(|c| c.class == "CtrlPopupButton");
        let mut m = crate::menu::Menu { anchor: anchor.to_vec(), items, checked, x: ax as f32, y: (ay + ah) as f32, w, hover: None, attached, room: self.root.rect.h as f32, ..Default::default() };
        self.opened_level = 0;
        if let Some(i) = checked {
            m.show_item(i);
        }
        (m.x, m.y) = menu_origin((m.x, m.y), (m.w, m.height()), (self.root.rect.w as f32, self.root.rect.h as f32));
        self.menu = Some(m);
        self.pressed = None;
        self.menu_press = None;
        self.menu_drag_from = (self.v2_controls && self.left_held).then_some(self.press_at);
    }

    /// [re:4c1d6e]: a sub menu opens beside the item of `parent` that opened
    /// it, its top 4 px above the item's, overlapping the parent by 2 px; on
    /// the left when it would leave the window or the parent already opened
    /// to the left of its own parent; then moved in to fit the window.
    fn open_cascade(&mut self, mut parent: crate::menu::Menu, i: usize, anchor: &[usize], items: Vec<String>, checked: Option<usize>) {
        let w = crate::menu::menu_width(&self.skin.styles, &mut self.fonts, &items, checked, 0.0);
        let (rw, rh) = (self.root.rect.w as f32, self.root.rect.h as f32);
        let left = parent.parents.last().is_some_and(|g| parent.x < g.x);
        let mut x = parent.x + parent.w - 2.0;
        if left || x + w > rw {
            x = parent.x + 2.0 - w;
        }
        let y = parent.item_y(i) - 4.0;
        let mut parents = std::mem::take(&mut parent.parents);
        parent.hover = Some(i);
        parents.push(parent);
        let mut m = crate::menu::Menu { anchor: anchor.to_vec(), items, checked, x, y, w, hover: None, attached: false, parents, room: rh, scroll: 0.0 };
        self.opened_level = m.level();
        if let Some(i) = checked {
            m.show_item(i);
        }
        (m.x, m.y) = menu_origin((m.x.max(0.0), m.y.max(0.0)), (m.w, m.height()), (rw, rh));
        self.menu = Some(m);
        self.menu_press = None;
    }

    /// Reports the pick of item `i` of the open menu at `level`; a sub menu
    /// item keeps the menus open for the sub menu the application opens.
    fn menu_pick(&mut self, level: usize, i: usize) -> Vec<UiEvent> {
        let Some(m) = self.menu.as_ref() else { return Vec::new() };
        let m = if level < m.level() { &m.parents[level] } else { m };
        let anchor = m.anchor.clone();
        let sub = m.opens_sub(i);
        let name = self.ctrl(&anchor).map(|c| c.name.clone()).unwrap_or_default();
        self.picked_level = (level, self.opened_level);
        if sub {
            self.close_menus_after(level);
            if let Some(m) = self.menu.as_mut() {
                m.hover = Some(i);
            }
            self.cascade = Some(i);
        } else {
            self.menu = None;
        }
        vec![UiEvent::MenuSelected { anchor, name, index: i }]
    }

    /// Closes the menus that cascade from the one at `level`.
    fn close_menus_after(&mut self, level: usize) {
        let Some(m) = self.menu.as_mut() else { return };
        if level >= m.level() {
            return;
        }
        let mut ps = std::mem::take(&mut m.parents);
        ps.truncate(level + 1);
        let mut top = ps.pop().expect("level");
        top.parents = ps;
        self.menu = Some(top);
    }

    /// The open menu level under (x, y) and its item there, innermost first.
    fn menu_level_at(&self, x: f32, y: f32) -> Option<(usize, Option<usize>)> {
        let m = self.menu.as_ref()?;
        if m.contains(x, y) {
            return Some((m.level(), m.item_at(x, y)));
        }
        (0..m.level()).rev().find(|&l| m.parents[l].contains(x, y)).map(|l| (l, m.parents[l].item_at(x, y)))
    }

    /// Scroll the menu under the pointer by `by` px ([`crate::menu::Menu::room`]);
    /// false without such a menu. The sub menus of its items close.
    fn scroll_menu(&mut self, by: f32) -> bool {
        let (x, y) = self.mouse;
        let Some((level, _)) = self.menu_level_at(x, y) else { return false };
        let Some(m) = self.menu.as_mut() else { return false };
        let at = if level < m.level() { &mut m.parents[level] } else { &mut *m };
        if !at.scrolls() {
            return false;
        }
        let to = at.scroll + by;
        if at.scroll_to(to) {
            self.close_menus_after(level);
            self.cascade = None;
            self.menu_press = None;
            if let Some(m) = self.menu.as_mut() {
                m.hover = m.item_at(x, y).filter(|&i| !m.opens_sub(i));
            }
        }
        true
    }

    /// While the pointer rests on an arrow row of a menu, its items scroll:
    /// `secs` since the last call.
    pub(crate) fn scroll_menu_at_arrow(&mut self, secs: f32) {
        const ROWS_PER_SECOND: f32 = 15.0;
        let (x, y) = self.mouse;
        let dir = self.menu.as_ref().and_then(|m| std::iter::once(m).chain(m.parents.iter().rev()).find(|m| m.contains(x, y))).and_then(|m| m.arrow_at(x, y));
        if let Some(dir) = dir {
            self.scroll_menu(dir * secs * ROWS_PER_SECOND * crate::menu::ITEM_H);
        }
    }

    /// The level of the menu whose item the last [`UiEvent::MenuSelected`]
    /// picked (0 for a menu opened by a control, 1 for its sub menu, ...).
    pub fn menu_picked_level(&self) -> usize {
        self.picked_level.0
    }

    /// The level of the last pick and the level of the menu the
    /// application opened last (a pick in a menu a sub menu cascades from
    /// has the smaller level), see [`crate::menu::Cascade`].
    pub fn menu_picked(&self) -> (usize, usize) {
        self.picked_level
    }

    /// The level the next opened menu gets: beside the sub menu item just
    /// picked, else 0.
    pub fn menu_opening_level(&self) -> usize {
        match (&self.menu, self.cascade) {
            (Some(m), Some(_)) => m.level() + 1,
            _ => 0,
        }
    }

    /// The modifier keys changed without a pointer move: the transmod
    /// cursor of the control under the pointer follows option at once
    /// (not during a drag, which keeps its press's cursor).
    pub fn modifiers_changed(&mut self) {
        if self.pressed.is_some() || self.split_drag.is_some() {
            return;
        }
        let (x, y) = self.mouse;
        let hit = self.hit(x, y);
        let Some(c) = self.ctrl(&hit).filter(|c| c.enabled) else { return };
        let (ox, oy) = self.origin(&hit);
        if let Some(cur) = crate::cursor::transmod(c, x - ox as f32, y - oy as f32, self.mods.alt) {
            self.cursor = cur;
        }
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) -> Vec<UiEvent> {
        // Drags change controls: only those repaint.
        if self.pressed.is_some() || self.split_drag.is_some() {
            return self.damage_only(|a| {
                let out = a.mouse_move_events(x, y);
                a.scroll_bar_drags(out)
            });
        }
        self.mouse_move_events(x, y)
    }

    /// A dragged scroll container bar scrolls its container (the editor
    /// does not see the bar's value).
    fn scroll_bar_drags(&mut self, out: Vec<UiEvent>) -> Vec<UiEvent> {
        out.into_iter()
            .filter(|e| {
                let UiEvent::ValueChanged { path, value, .. } = e else { return true };
                let Some(axis) = self.ctrl(path).and_then(|c| c.attr(crate::scroll::BAR)).map(str::to_string) else { return true };
                if let Some(c) = path.split_last().and_then(|(_, p)| self.ctrl_mut(p)) {
                    crate::scroll::from_bar(c, &axis, *value);
                }
                self.dirty = true;
                false
            })
            .collect()
    }

    /// Run an input handler; when it asks for a whole repaint, repaint only
    /// the controls it changed instead (where they were and are). Events
    /// for custom-drawn controls keep the whole repaint: the application
    /// draws them from its own state.
    fn damage_only(&mut self, f: impl FnOnce(&mut App) -> Vec<UiEvent>) -> Vec<UiEvent> {
        if self.dirty {
            return f(self);
        }
        let before = self.marks();
        let out = f(self);
        let custom = out.iter().any(|e| matches!(e, UiEvent::Mouse { .. } | UiEvent::Wheel { .. }));
        if self.dirty && !custom {
            self.dirty = false;
            self.invalidate_tree_changes(&before);
        }
        out
    }

    /// [re:4c1d6e]: the item under the pointer becomes the target; a menu
    /// cascading from another item closes, and a sub menu item opens its
    /// sub menu at once. Over the item whose sub menu is open, or outside
    /// the menus, the menus stay.
    fn menu_hover(&mut self, x: f32, y: f32) -> Vec<UiEvent> {
        let Some((level, h)) = self.menu_level_at(x, y) else {
            if let Some(m) = self.menu.as_mut() {
                m.hover = None;
            }
            return Vec::new();
        };
        let Some(m) = self.menu.as_mut() else { return Vec::new() };
        // A menu with a sub menu open keeps it over its opener and over
        // what is no item there (dividers, disabled items).
        if level < m.level() && (h.is_none() || m.parents[level].hover == h) {
            return Vec::new();
        }
        let changed = level < m.level() || m.hover != h;
        let at = if level < m.level() { &m.parents[level] } else { &*m };
        if let Some(i) = h.filter(|&i| changed && at.opens_sub(i)) {
            return self.menu_pick(level, i);
        }
        self.close_menus_after(level);
        if let Some(m) = self.menu.as_mut() {
            m.hover = h;
        }
        Vec::new()
    }

    fn mouse_move_events(&mut self, x: f32, y: f32) -> Vec<UiEvent> {
        self.mouse = (x, y);
        self.clear_wheel_part();
        let mut out = Vec::new();
        if self.edit_drag {
            if let Some(pos) = self.edit_pos_at(x) {
                self.with_edit(|e, t| e.set_caret(t, pos, true));
            }
            return out;
        }
        if let (Some(i), Some(m)) = (self.menu_slider, self.menu.as_mut()) {
            if let Some(v) = m.slider_at(i, x) {
                m.items[i] = crate::menu::slider_item(v);
                out.push(UiEvent::MenuSlider { anchor: m.anchor.clone(), index: i, value: v });
            }
            return out;
        }
        if self.menu.is_some() {
            // Only the menus repaint (see `render_frame_with`).
            self.cascade = None;
            return self.menu_hover(x, y);
        }
        if let Some((path, start)) = self.split_drag.clone() {
            return self.split_move(&path, start, x, y, false);
        }
        if self.sizer_drag.is_some() {
            self.sizer_move(x, y);
            return out;
        }
        if let Some(from) = self.custom_pressed.clone().or_else(|| self.pressed.as_ref().map(|p| p.0.clone())) {
            let (px, py) = self.press_at;
            if (x - px).hypot(y - py) >= DRAG_THRESHOLD {
                self.dragging = true;
            }
            if self.dragging {
                let (w, h) = (self.root.rect.w as f32, self.root.rect.h as f32);
                let outside = x < 0.0 || y < 0.0 || x >= w || y >= h;
                if outside && !self.drag_left {
                    self.drag_left = true;
                    out.push(UiEvent::DragOut { from: from.clone() });
                }
                let to = self.hit(x, y);
                if !to.starts_with(&from) {
                    out.push(UiEvent::DragOver { from, to, x, y });
                }
            }
        }
        if let Some(p) = self.custom_pressed.clone().or_else(|| self.custom_right.clone()) {
            out.insert(0, self.custom_event(p, MouseKind::Drag));
            return out;
        }
        if let Some((path, x0, y0, v0)) = self.pressed.clone() {
            if self.v2_controls {
                if let Some(ev) = self.v2_drag(&path, (x0, y0, v0), x, y) {
                    out.extend(ev);
                    return out;
                }
            }
            // Opt-in slider options (control attribute, else style).
            let (flip, detent) = self
                .ctrl(&path)
                .map(|c| {
                    let st = if self.skin.styles.styles.contains_key(&c.style) { c.style.as_str() } else { "ApplicationStyle" };
                    let flip = crate::render::opt_bool(&self.skin.styles, st, c, "optFlipDirection", false);
                    (flip, crate::render::opt_f32(&self.skin.styles, st, c, "realCentreDetent", 0.03))
                })
                .unwrap_or((false, 0.0));
            let m = self.mods;
            let self_fine = self.fine_drag && m.shift && !m.cmd && !m.alt && !m.ctrl;
            let Some(c) = self.ctrl_mut(&path) else { return out };
            let dir = if flip { -1.0 } else { 1.0 };
            let mut range_moved = false;
            let value = match c.class.as_str() {
                // [re:4ee9e7]: up raises value01 by 1 per 200 px (2000 px
                // with shift).
                "CtrlValueBox" => Some((v0 + (y0 - y) / if m.shift { 2000.0 } else { 200.0 }).clamp(0.0, 1.0)),
                "CtrlKnob" | "CtrlTransmodKnob" => {
                    let fine = self_fine;
                    Some((v0 + (y0 - y) / if fine { DRAG_RANGE * 10.0 } else { DRAG_RANGE }).clamp(0.0, 1.0))
                }
                "CtrlSlider" | "CtrlTransmodSlider" if !flip => Some(if c.rect.w < c.rect.h {
                    (v0 + (y0 - y) / (c.rect.h - c.rect.w).max(1) as f32).clamp(0.0, 1.0)
                } else {
                    (v0 + (x - x0) / (c.rect.w - c.rect.h).max(1) as f32).clamp(0.0, 1.0)
                }),
                // `optFlipDirection` sliders, and pan sliders (snapping to
                // the centre within `realCentreDetent`, default 0.03).
                "CtrlSlider" | "CtrlTransmodSlider" | "CtrlPanSlider" => {
                    let v = if c.rect.w < c.rect.h {
                        (v0 + dir * (y0 - y) / (c.rect.h - c.rect.w).max(1) as f32).clamp(0.0, 1.0)
                    } else {
                        (v0 + dir * (x - x0) / (c.rect.w - c.rect.h).max(1) as f32).clamp(0.0, 1.0)
                    };
                    Some(if c.class == "CtrlPanSlider" && (v - 0.5).abs() < detent { 0.5 } else { v })
                }
                // Range sliders move the handle the press picked
                // (`dragPart` low / high), kept on its side of the other.
                "CtrlRangeSlider" => {
                    let v =
                        if c.rect.w < c.rect.h { (v0 + (y0 - y) / (c.rect.h - c.rect.w).max(1) as f32).clamp(0.0, 1.0) } else { (v0 + (x - x0) / (c.rect.w - c.rect.h).max(1) as f32).clamp(0.0, 1.0) };
                    let (lo, hi) = crate::render::range_values(c);
                    let (key, v) = if c.attr("dragPart") == Some("low") { ("valueLow", v.min(hi)) } else { ("valueHigh", v.max(lo)) };
                    if (v - c.attr_f32(key, 0.0)).abs() > 1e-6 {
                        c.set_attr(key, v.to_string());
                        c.value = v;
                        out.push(UiEvent::ValueChanged { path: path.clone(), name: c.name.clone(), id: c.id, value: v });
                        range_moved = true;
                    }
                    None
                }
                // Scroll position 0..1 over the track minus the thumb
                // (`realPage`, the visible fraction).
                "CtrlScrollBar" => {
                    let page = c.attr_f32("realPage", 1.0).clamp(0.0, 1.0);
                    let (d, len) = if c.rect.w < c.rect.h { (y - y0, c.rect.h) } else { (x - x0, c.rect.w) };
                    Some((v0 + d / (len as f32 * (1.0 - page)).max(1.0)).clamp(0.0, 1.0))
                }
                _ => None,
            };
            if let Some(v) = value {
                // A primary drag on a modulated knob moves the base.
                if c.attr("dragPart") == Some("primary") {
                    if (v - c.attr_f32("baseValue", 0.0)).abs() > 1e-6 {
                        c.set_attr("baseValue", v.to_string());
                        out.push(UiEvent::ValueChanged { path: path.clone(), name: c.name.clone(), id: c.id, value: v });
                        self.dirty = true;
                    }
                } else if (v - c.value).abs() > 1e-6 {
                    c.value = v;
                    out.push(UiEvent::ValueChanged { path: path.clone(), name: c.name.clone(), id: c.id, value: v });
                    self.dirty = true;
                }
            }
            if range_moved {
                self.dirty = true;
            }
            return out;
        }
        let hit = self.hit(x, y);
        self.cursor = crate::cursor::Cursor::Arrow;
        if let Some(c) = self.ctrl(&hit).filter(|c| c.enabled) {
            let (ox, oy) = self.origin(&hit);
            let mut cur = crate::cursor::transmod(c, x - ox as f32, y - oy as f32, self.mods.alt);
            // [re:18130b]: the NW-SE resize cursor.
            if c.class == "CtrlWindowSizer" {
                cur = Some(crate::cursor::Cursor::ResizeNwse);
            }
            // Splitter bar enter: resize cursor unless locked.
            if crate::splitter::on_bar(c, x as i32 - ox, y as i32 - oy) && !crate::splitter::locked(c) && crate::splitter::draggable(c) {
                cur = Some(if crate::splitter::vertical(c) { crate::cursor::Cursor::UpDown } else { crate::cursor::Cursor::LeftRight });
            }
            if let Some(cur) = cur {
                self.cursor = cur;
            }
        }
        if let Some(p) = self.custom(&hit) {
            let (ox, oy) = self.origin(&p);
            let overload = self.ctrl(&p).map(|c| c.overload.clone()).unwrap_or_default();
            out.push(UiEvent::Hover { path: p, overload, x: x - ox as f32, y: y - oy as f32 });
        }
        let target = self.interactive(&hit);
        if target != self.hover {
            // Only the controls entered and left repaint.
            if let Some(old) = self.hover.take() {
                if let Some(c) = self.ctrl_mut(&old) {
                    c.hover = false;
                }
                let r = self.abs_rect(&old);
                self.invalidate_rect(r);
            }
            if let Some(new) = &target {
                if let Some(c) = self.ctrl_mut(new) {
                    c.hover = true;
                }
                let r = self.abs_rect(new);
                self.invalidate_rect(r);
            }
            out.push(UiEvent::HoverChanged { path: target.clone() });
            self.hover = target;
        }
        out
    }

    /// A control style number (the control's attribute, else its style's).
    fn opt_num(&self, c: &Ctrl, k: &str, default: f32) -> f32 {
        let st = if self.skin.styles.styles.contains_key(&c.style) { c.style.as_str() } else { "ApplicationStyle" };
        crate::render::opt_f32(&self.skin.styles, st, c, k, default)
    }

    /// Set the control at `path` to `v` (or its `baseValue` when the drag
    /// edits the base) and report a change.
    fn v2_set(&mut self, path: &[usize], v: f32, base: bool, out: &mut Vec<UiEvent>) {
        let Some(c) = self.ctrl_mut(path) else { return };
        let old = if base { c.attr_f32("baseValue", 0.0) } else { c.value };
        if (v - old).abs() <= 1e-6 {
            return;
        }
        if base {
            c.set_attr("baseValue", v.to_string());
        } else {
            c.value = v;
        }
        out.push(UiEvent::ValueChanged { path: path.to_vec(), name: c.name.clone(), id: c.id, value: v });
        self.dirty = true;
    }

    /// Set a modulated transmod control's base to `base` keeping the
    /// modulation end at `end`: the depth becomes `end − base` (shown as
    /// the value `(depth + 1) / 2` and in `modDepth`). Reported as one
    /// [`UiEvent::ValueChanged`] carrying the base, with `dragPart`
    /// `primary` and `dragEnd` set on the control.
    fn v2_set_base_keep_end(&mut self, path: &[usize], base: f32, end: f32, out: &mut Vec<UiEvent>) {
        let Some(c) = self.ctrl_mut(path) else { return };
        if (base - c.attr_f32("baseValue", 0.0)).abs() <= 1e-6 {
            return;
        }
        let depth = end - base;
        c.set_attr("baseValue", base.to_string());
        c.set_attr("modDepth", depth.to_string());
        c.value = (depth + 1.0) / 2.0;
        out.push(UiEvent::ValueChanged { path: path.to_vec(), name: c.name.clone(), id: c.id, value: base });
        self.dirty = true;
    }

    /// A drag of a second-generation stock control ([`crate::v2ctl`]);
    /// `None` for other controls. `anchor` is the press (or last
    /// re-anchoring) point and value.
    fn v2_drag(&mut self, path: &[usize], anchor: (f32, f32, f32), x: f32, y: f32) -> Option<Vec<UiEvent>> {
        use crate::v2ctl as v2;
        let class = self.ctrl(path)?.class.clone();
        if !matches!(class.as_str(), "CtrlKnob" | "CtrlTransmodKnob" | "CtrlSlider" | "CtrlTransmodSlider" | "CtrlValueBox" | "CtrlTempoBox") {
            return None;
        }
        let c = self.ctrl(path)?.clone();
        let c = &c;
        let (macro_px, micro_px) = (self.opt_num(c, "realMacroValueScalar", 200.0), self.opt_num(c, "realMicroValueScaler", 2000.0));
        let (w, h) = (c.rect.w, c.rect.h);
        let base_part = c.attr("dragPart") == Some("primary");
        let depth = c.attr("editingDepth") == Some("true");
        let m = self.mods;
        let (mut x0, mut y0, mut v0) = anchor;
        // Transmod controls and sliders measure from the press, starting
        // again where the modifiers change.
        if m != self.press_mods && matches!(class.as_str(), "CtrlTransmodKnob" | "CtrlSlider" | "CtrlTransmodSlider") {
            (x0, y0, v0) = (x, y, if base_part { c.attr_f32("baseValue", 0.0) } else { c.value });
            self.press_mods = m;
            self.pressed = Some((path.to_vec(), x0, y0, v0));
        }
        let fine = v2::fine(m);
        let knob_d = (y0 - y) / v2::knob_range(m, macro_px, micro_px);
        let mut out = Vec::new();
        match class.as_str() {
            // Knobs and tempo boxes move by the travel since the last move.
            "CtrlKnob" => {
                let v = (v0 + knob_d).clamp(0.0, 1.0);
                self.pressed = Some((path.to_vec(), x, y, v));
                self.v2_set(path, v, false, &mut out);
            }
            "CtrlTempoBox" => {
                let whole = c.attr("dragPart") == Some("whole");
                let (t, frac) = v2::tempo_drag(v0, c.attr_f32("tempoFrac", 0.0), whole, knob_d);
                self.pressed = Some((path.to_vec(), x, y, t));
                if let Some(c) = self.ctrl_mut(path) {
                    c.set_attr("tempoFrac", frac.to_string());
                    c.text = format!("{t:.2}");
                }
                self.v2_set(path, t, false, &mut out);
            }
            "CtrlTransmodKnob" | "CtrlTransmodSlider" => {
                let d = if class == "CtrlTransmodKnob" {
                    knob_d
                } else {
                    let thumb = v2::transmod_slider_thumb(w, c.attr_f32("realModDim", 0.25), c.attr_f32("realSliderPortion", 1.0));
                    (y0 - y) / v2::slider_divisor(m, macro_px) / (h - thumb).max(1) as f32
                };
                if let (true, Some(end)) = (base_part, c.attr("dragEnd").and_then(|e| e.parse::<f32>().ok())) {
                    // [re:081d3e] mode 1: the base alone moves (knobs snap
                    // it onto the end); the end stays, the depth follows.
                    let base = if class == "CtrlTransmodKnob" { v2::snap_to(v0, d, end, fine) } else { (v0 + d).clamp(0.0, 1.0) };
                    self.v2_set_base_keep_end(path, base, end, &mut out);
                } else if base_part || !depth {
                    self.v2_set(path, (v0 + d).clamp(0.0, 1.0), base_part, &mut out);
                } else {
                    // The modulation end moves and snaps onto the base, so
                    // a drag back to the base clears the depth (the
                    // original snaps only on knobs).
                    let base = c.attr_f32("baseValue", 0.0);
                    let snap = Some(fine);
                    let dep = v2::depth_after(base, v0 * 2.0 - 1.0, d, snap);
                    self.v2_set(path, (dep + 1.0) / 2.0, false, &mut out);
                }
            }
            "CtrlSlider" => {
                let flip = self.opt_bool(c, "optFlipDirection");
                let dir = if flip { -1.0 } else { 1.0 };
                let thumb = v2::slider_thumb(w, h, self.opt_num(c, "realSliderPortion", 1.0));
                let (delta, len) = if w < h { (y0 - y, h) } else { (x - x0, w) };
                let v = (v0 + dir * delta / v2::slider_divisor(m, macro_px) / (len - thumb).max(1) as f32).clamp(0.0, 1.0);
                self.v2_set(path, v, false, &mut out);
            }
            // Value boxes: their value in units over `realMinValue` ..
            // `realMaxValue`, a full range per turn ([re:a83c51]).
            _ => {
                let (lo, hi) = (c.attr_f32("realMinValue", 0.0), c.attr_f32("realMaxValue", 1.0));
                let v = (v0 + knob_d * (hi - lo)).clamp(lo.min(hi), hi.max(lo));
                self.v2_set(path, v, false, &mut out);
            }
        }
        Some(out)
    }

    /// A press on a tempo box ([re:b0c3e9]): with option a tap ([re:71d2a8]),
    /// else a drag of the whole part (left half) or the fraction.
    fn tempo_press(&mut self, p: &[usize]) -> Vec<UiEvent> {
        let (x, y) = self.mouse;
        let (ox, _) = self.origin(p);
        let (alt, mods) = (self.mods.alt, self.mods);
        if !alt {
            self.tap.reset();
        }
        let Some(c) = self.ctrl_mut(p) else { return Vec::new() };
        let tempo = c.text.trim().parse::<f32>().unwrap_or(c.value).clamp(crate::v2ctl::TEMPO_RANGE.0, crate::v2ctl::TEMPO_RANGE.1);
        c.value = tempo;
        let mut out = vec![UiEvent::Pressed { path: p.to_vec(), name: c.name.clone() }];
        if alt {
            if let Some(bpm) = self.tap.tap(std::time::Instant::now()) {
                let bpm = bpm.clamp(crate::v2ctl::TEMPO_RANGE.0, crate::v2ctl::TEMPO_RANGE.1);
                if let Some(c) = self.ctrl_mut(p) {
                    c.value = bpm;
                    c.text = format!("{bpm:.2}");
                    out.push(UiEvent::ValueChanged { path: p.to_vec(), name: c.name.clone(), id: c.id, value: bpm });
                }
                self.dirty = true;
            }
            return out;
        }
        let whole = x - (ox as f32) < (c.rect.w / 2) as f32;
        c.set_attr("dragPart", if whole { "whole" } else { "fraction" }.into());
        self.press_at = (x, y);
        self.dragging = false;
        self.drag_left = false;
        self.press_mods = mods;
        self.pressed = Some((p.to_vec(), x, y, tempo));
        out
    }

    /// A wheel step on a transmod knob ([re:c7e2d4]): unmodulated it moves
    /// the value; modulated, the ring moves the depth (the modulation end,
    /// kept in 0..1) and the centre the base.
    fn v2_wheel_knob(&mut self, p: &[usize], step: f32) -> Vec<UiEvent> {
        let (mx, my) = self.mouse;
        let (ox, oy) = self.origin(p);
        let Some(c) = self.ctrl(p) else { return Vec::new() };
        let d = step / crate::v2ctl::transmod_wheel(self.mods);
        let mut out = Vec::new();
        if c.attr("editingDepth") != Some("true") {
            let v = (c.value + d).clamp(0.0, 1.0);
            self.v2_set(p, v, false, &mut out);
            return out;
        }
        let centre = crate::cursor::knob_centre(c, mx - ox as f32, my - oy as f32);
        let base = c.attr_f32("baseValue", 0.0);
        let end = base + c.value * 2.0 - 1.0;
        let alt = self.mods.alt;
        if centre {
            if let Some(c) = self.ctrl_mut(p) {
                c.set_attr("dragPart", "primary".into());
                // With option the base alone moves (mode 1).
                if alt {
                    c.set_attr("dragEnd", end.to_string());
                }
            }
            self.wheel_part = Some(p.to_vec());
            if alt {
                self.v2_set_base_keep_end(p, (base + d).clamp(0.0, 1.0), end, &mut out);
            } else {
                self.v2_set(p, (base + d).clamp(0.0, 1.0), true, &mut out);
            }
        } else {
            let dep = crate::v2ctl::depth_after(base, c.value * 2.0 - 1.0, d, None);
            self.v2_set(p, (dep + 1.0) / 2.0, false, &mut out);
        }
        out
    }

    /// Forget the base edit marker a wheel step left on a knob.
    fn clear_wheel_part(&mut self) {
        if let Some(p) = self.wheel_part.take() {
            if self.pressed.as_ref().is_none_or(|q| q.0 != p) {
                if let Some(c) = self.ctrl_mut(&p) {
                    c.remove_attr("dragPart");
                    c.remove_attr("dragEnd");
                }
            }
        }
    }

    /// [re:9d0c14]: step the value (attrs `realMin`, `realMax`,
    /// `realStep`; defaults 0, 100, 1) and show it as text.
    fn step(&mut self, path: &[usize], dir: f32) -> Vec<UiEvent> {
        let Some(c) = self.ctrl_mut(path) else { return Vec::new() };
        let (lo, hi, st) = (c.attr_f32("realMin", 0.0), c.attr_f32("realMax", 100.0), c.attr_f32("realStep", 1.0));
        let v = (c.value + dir * st).clamp(lo, hi);
        if v == c.value {
            return Vec::new();
        }
        c.value = v;
        c.text = stepper_text(v, st);
        self.dirty = true;
        let c = self.ctrl(path).unwrap();
        vec![UiEvent::ValueChanged { path: path.to_vec(), name: c.name.clone(), id: c.id, value: v }]
    }

    fn stepper_at(&self, hit: &[usize]) -> Option<Vec<usize>> {
        (0..=hit.len()).rev().map(|n| hit[..n].to_vec()).find(|p| self.ctrl(p).is_some_and(|c| c.class == "CtrlValueStepper" && c.enabled && c.overload.is_empty()))
    }

    pub fn mouse_wheel(&mut self, dy: f32) -> Vec<UiEvent> {
        let dx = if self.mods.shift { dy } else { 0.0 };
        self.damage_only(|a| a.mouse_wheel_events(dy, dx))
    }

    /// A wheel or trackpad scroll: `dx` / `dy` as the platform reports
    /// them (positive = right / up), in lines or (`lines` false) pixels.
    /// The innermost scroll container under the mouse (see
    /// [`crate::scroll`]) takes it; else steppers and custom controls get
    /// the dominant axis in lines, as [`App::mouse_wheel`].
    pub fn mouse_scroll(&mut self, dx: f32, dy: f32, lines: bool) -> Vec<UiEvent> {
        // A menu with more items than fit takes the wheel, three rows a line.
        if self.scroll_menu(if lines { -dy * 3.0 * crate::menu::ITEM_H } else { -dy }) {
            return Vec::new();
        }
        let hit = self.hit(self.mouse.0, self.mouse.1);
        if self.v2_controls {
            self.clear_wheel_part();
            // [re:3a9d20]: one ±1 step per event; the innermost transmod
            // knob or draggable value box takes it (plain knobs and
            // sliders pass it on, [re:7b30e1] [re:2f61aa]).
            let step = crate::v2ctl::wheel_step(dx, dy);
            let target = (0..=hit.len())
                .rev()
                .map(|n| hit[..n].to_vec())
                .find(|p| self.ctrl(p).is_some_and(|c| c.enabled && c.overload.is_empty() && (c.class == "CtrlTransmodKnob" || (c.class == "CtrlValueBox" && c.attr_bool("optCanBeDragged", true)))));
            if let (Some(p), true) = (target, step != 0.0) {
                return self.damage_only(|a| {
                    if a.ctrl(&p).is_some_and(|c| c.class == "CtrlValueBox") {
                        // [re:a83c51]: Increment / Decrement by `realIncDecRange`.
                        let Some(c) = a.ctrl(&p) else { return Vec::new() };
                        let (lo, hi) = (c.attr_f32("realMinValue", 0.0), c.attr_f32("realMaxValue", 1.0));
                        let v = (c.value + step * c.attr_f32("realIncDecRange", 1.0)).clamp(lo.min(hi), hi.max(lo));
                        let mut out = Vec::new();
                        a.v2_set(&p, v, false, &mut out);
                        return out;
                    }
                    a.v2_wheel_knob(&p, step)
                });
            }
        }
        let container = self.stepper_at(&hit).is_none().then(|| (0..=hit.len()).rev().map(|n| hit[..n].to_vec()).find(|p| self.ctrl(p).is_some_and(crate::scroll::scrollable))).flatten();
        if let Some(p) = container {
            let shift = self.mods.shift;
            return self.damage_only(|a| {
                if let Some(c) = a.ctrl_mut(&p) {
                    if crate::scroll::wheel(c, -dx, -dy, lines, shift) {
                        a.dirty = true;
                    }
                }
                Vec::new()
            });
        }
        let d = if dy.abs() >= dx.abs() { dy } else { dx };
        let side = if dx.abs() > dy.abs() {
            dx
        } else if self.mods.shift && dx == 0.0 {
            dy
        } else {
            0.0
        };
        let unit = |v: f32| if lines { v } else { v / 18.0 };
        self.damage_only(|a| a.mouse_wheel_events(unit(d), unit(side)))
    }

    fn mouse_wheel_events(&mut self, dy: f32, dx: f32) -> Vec<UiEvent> {
        let hit = self.hit(self.mouse.0, self.mouse.1);
        if let Some(p) = self.stepper_at(&hit) {
            return self.step(&p, dy.signum());
        }
        let Some(p) = self.custom(&hit) else { return Vec::new() };
        let overload = self.ctrl(&p).map(|c| c.overload.clone()).unwrap_or_default();
        self.dirty = true;
        vec![UiEvent::Wheel { path: p, overload, dy, dx }]
    }

    /// Escape: an open menu closes ([re:f3a7e2]; the same in both
    /// originals). Returns whether one was open.
    pub fn escape(&mut self) -> bool {
        self.cascade = None;
        if self.menu.take().is_none() {
            return false;
        }
        self.menu_slider = None;
        self.dirty = true;
        true
    }

    /// A key with no text box editing (see [`UiEvent::Shortcut`]).
    pub fn shortcut(&mut self, key: &str) -> Vec<UiEvent> {
        if self.editing.is_some() {
            return Vec::new();
        }
        vec![UiEvent::Shortcut { key: key.to_string(), cmd: self.mods.cmd, shift: self.mods.shift, alt: self.mods.alt, ctrl: self.mods.ctrl }]
    }

    /// Start editing a text box (as if it was clicked).
    pub fn begin_edit(&mut self, path: &[usize]) {
        let _ = self.commit_edit();
        self.start_edit(path.to_vec());
    }

    /// Edit the text box at `path` with its text selected.
    fn start_edit(&mut self, path: Vec<usize>) {
        let Some(c) = self.ctrl_mut(&path) else { return };
        c.set_attr("editing", "true".into());
        let e = crate::edit::Edit::new(path, &c.text);
        self.editing = Some(e);
        self.show_edit();
    }

    /// Hand the caret and the selection to the drawing; only the box is
    /// repainted.
    fn show_edit(&mut self) {
        let Some(e) = self.editing.take() else { return };
        let (x, y) = self.origin(&e.path);
        let size = self.ctrl_mut(&e.path).map(|c| {
            c.set_attr(crate::edit::CARET, e.caret.to_string());
            c.set_attr(crate::edit::ANCHOR, e.anchor.to_string());
            (c.rect.w, c.rect.h)
        });
        if let Some((w, h)) = size {
            self.invalidate_rect(Rect::new(x, y, w, h));
        }
        self.editing = Some(e);
    }

    /// Change the edited text or its selection.
    fn with_edit<R>(&mut self, f: impl FnOnce(&mut crate::edit::Edit, &mut String) -> R) -> Option<R> {
        let mut e = self.editing.take()?;
        let r = self.ctrl_mut(&e.path).map(|c| f(&mut e, &mut c.text));
        self.editing = Some(e);
        self.show_edit();
        r
    }

    /// The edited box's selected text (for the clipboard).
    pub fn edit_selection(&self) -> Option<String> {
        let e = self.editing.as_ref()?;
        let s = e.selected(&self.ctrl(&e.path)?.text);
        (!s.is_empty()).then(|| s.to_string())
    }

    /// Cut the edited box's selection.
    pub fn edit_cut(&mut self) -> Option<String> {
        self.with_edit(|e, t| e.cut(t)).flatten()
    }

    pub fn edit_select_all(&mut self) {
        self.with_edit(|e, t| e.select_all(t));
    }

    pub fn edit_undo(&mut self, redo: bool) {
        self.with_edit(|e, t| if redo { e.redo(t) } else { e.undo(t) });
    }

    /// The character boundary of the edited text nearest to root `x`.
    fn edit_pos_at(&mut self, x: f32) -> Option<usize> {
        let e = self.editing.as_ref()?;
        let (path, caret) = (e.path.clone(), e.caret);
        let ox = self.origin(&path).0 as f32;
        let mut c = &self.root;
        for &i in &path {
            c = c.children.get(i)?;
        }
        let (font, x0, w) = crate::render::edit_layout(&self.skin.styles, c);
        let chars: Vec<char> = c.text.chars().collect();
        let scroll = crate::render::edit_scroll(&mut self.fonts, &font, &c.text, caret, w);
        let lx = x - ox - x0 + scroll;
        let mut at = 0.0;
        let mut buf = [0u8; 4];
        for (i, ch) in chars.iter().enumerate() {
            let adv = self.fonts.measure(&font, ch.encode_utf8(&mut buf)).0;
            if lx < at + adv * 0.5 {
                return Some(i);
            }
            at += adv;
        }
        Some(chars.len())
    }

    /// The next (`back`: previous) text box after `path` in the nearest
    /// enclosing panel that holds another one, at most two levels up.
    fn next_field(&self, path: &[usize], back: bool) -> Option<Vec<usize>> {
        fn boxes(c: &Ctrl, path: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
            for (i, k) in c.children.iter().enumerate().filter(|(_, k)| k.visible) {
                path.push(i);
                if matches!(k.class.as_str(), "CtrlTextBox" | "CtrlValueBox" | "CtrlSearchBox") && k.enabled && !k.passive {
                    out.push(path.clone());
                }
                boxes(k, path, out);
                path.pop();
            }
        }
        if !self.ctrl(path).is_some_and(|c| matches!(c.class.as_str(), "CtrlTextBox" | "CtrlValueBox" | "CtrlSearchBox")) {
            return None;
        }
        for up in 1..=path.len().min(2) {
            let mut host = path[..path.len() - up].to_vec();
            let mut found = Vec::new();
            boxes(self.ctrl(&host)?, &mut host, &mut found);
            let Some(i) = found.iter().position(|p| p == path) else { continue };
            if found.len() > 1 {
                let n = found.len();
                return Some(found.swap_remove(if back { (i + n - 1) % n } else { (i + 1) % n }));
            }
        }
        None
    }

    /// An inline edit box ([re:c8b896] and the rename
    /// boxes): a [re:ba0ee3] named `name` at `rect` under `parent` holding
    /// `text` (replacing an earlier one), editing at once.
    pub fn open_edit_box(&mut self, parent: &[usize], name: &str, rect: crate::Rect, text: String) {
        let Some(host) = self.ctrl_mut(parent) else { return };
        host.children.retain(|k| k.name != name);
        let mut edit = Ctrl { class: "CtrlLabel".into(), name: name.into(), visible: true, enabled: true, ..Ctrl::default() };
        edit.set_rect(rect);
        edit.text = text;
        host.children.push(edit);
        let path = [parent, &[host.children.len() - 1]].concat();
        self.begin_edit(&path);
    }

    /// Mouse position (root coordinates).
    pub fn mouse_pos(&self) -> (f32, f32) {
        self.mouse
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    fn commit_edit(&mut self) -> Vec<UiEvent> {
        let Some(crate::edit::Edit { path, .. }) = self.editing.take() else { return Vec::new() };
        self.edit_drag = false;
        self.dirty = true;
        let Some(c) = self.ctrl_mut(&path) else { return Vec::new() };
        Self::end_edit(c);
        vec![UiEvent::TextCommitted { name: c.name.clone(), text: c.text.clone(), path }]
    }

    fn cancel_edit(&mut self) {
        if let Some(crate::edit::Edit { path, orig, .. }) = self.editing.take() {
            if let Some(c) = self.ctrl_mut(&path) {
                c.text = orig;
                Self::end_edit(c);
            }
            self.edit_drag = false;
            self.dirty = true;
        }
    }

    fn end_edit(c: &mut Ctrl) {
        c.remove_attr("editing");
        c.remove_attr(crate::edit::CARET);
        c.remove_attr(crate::edit::ANCHOR);
    }

    /// Typed or pasted text for the focused text box, in place of its
    /// selection; returns false when nothing has the keyboard (so the host
    /// gets the key).
    pub fn key_text(&mut self, text: &str) -> bool {
        self.with_edit(|e, t| e.insert(t, text)).is_some()
    }

    /// Editing keys ([re:f26c4b], [re:e25508]): "Enter" commits, "Tab"
    /// commits and edits the next text box (with shift the previous one),
    /// "Escape" cancels, "Backspace" and "Delete" delete, "Left" / "Right"
    /// move the caret (with option by word, with command to the line's
    /// ends; off macOS the shortcut modifier moves by word), "Home" /
    /// "End" go to the line's ends, and shift extends the selection. Other
    /// keys are swallowed. Returns events and whether the key was used.
    pub fn key_named(&mut self, key: &str) -> (Vec<UiEvent>, bool) {
        use crate::edit::Move;
        let Some(path) = self.editing.as_ref().map(|e| e.path.clone()) else { return (Vec::new(), false) };
        let m = self.mods;
        let mac = cfg!(target_os = "macos");
        let (word, line) = (m.alt || (!mac && m.cmd), mac && m.cmd);
        let step = |left: bool| match (line, word, left) {
            (true, _, true) => Move::Start,
            (true, _, false) => Move::End,
            (_, true, true) => Move::WordLeft,
            (_, true, false) => Move::WordRight,
            (_, _, true) => Move::Left,
            (_, _, false) => Move::Right,
        };
        match key {
            "Enter" => return (self.commit_edit(), true),
            "Tab" => {
                let next = self.next_field(&path, m.shift);
                let out = self.commit_edit();
                if let Some(p) = next {
                    self.start_edit(p);
                }
                return (out, true);
            }
            "Escape" => self.cancel_edit(),
            "Backspace" | "Delete" => {
                self.with_edit(|e, t| e.delete(t, key == "Delete"));
            }
            "Left" | "Right" => {
                self.with_edit(|e, t| e.move_caret(t, step(key == "Left"), m.shift));
            }
            "Home" | "End" => {
                self.with_edit(|e, t| e.move_caret(t, if key == "Home" { Move::Start } else { Move::End }, m.shift));
            }
            _ => {}
        }
        (Vec::new(), true)
    }

    pub fn mouse_down(&mut self, button: MouseButton) -> Vec<UiEvent> {
        self.damage_only(|a| a.mouse_down_events(button))
    }

    fn mouse_down_events(&mut self, button: MouseButton) -> Vec<UiEvent> {
        self.clear_wheel_part();
        self.ctrl_press = self.ctrl_click_right && button == MouseButton::Left && self.mods.ctrl;
        let button = if self.ctrl_press { MouseButton::Right } else { button };
        if button == MouseButton::Left {
            self.left_held = true;
        }
        let (x, y) = self.mouse;
        let hit = self.hit(x, y);
        // A press in the box being edited places the caret (shift extends
        // the selection, a double click selects the word); its drag
        // selects. A search box's icons keep their own clicks.
        if button == MouseButton::Left {
            if let Some(p) = self.editing.as_ref().map(|e| e.path.clone()).filter(|p| hit.starts_with(p)) {
                let icon = self.ctrl(&p).filter(|c| c.class == "CtrlSearchBox").is_some_and(|c| {
                    let (lx, w, h) = (x - self.origin(&p).0 as f32, c.rect.w as f32, c.rect.h as f32);
                    lx < h || (lx >= w - h && !c.text.is_empty())
                });
                if !icon {
                    let word = self.double_click(&p).is_some();
                    let shift = self.mods.shift;
                    if let Some(pos) = self.edit_pos_at(x) {
                        self.with_edit(|e, t| if word { e.select_word(t, pos) } else { e.set_caret(t, pos, shift) });
                        self.edit_drag = !word;
                    }
                    return Vec::new();
                }
            }
        }
        // A click anywhere else commits a pending text edit.
        let mut committed = self.commit_edit();
        let text_box = (0..=hit.len())
            .rev()
            .map(|n| hit[..n].to_vec())
            .find(|p| self.ctrl(p).is_some_and(|c| matches!(c.class.as_str(), "CtrlTextBox" | "CtrlValueBox" | "CtrlTempoBox" | "CtrlSearchBox") && c.enabled && !c.passive));
        // [re:b0c3e9]: a tempo box press drags or taps; a double click
        // without option edits.
        if button == MouseButton::Left {
            if let Some(p) = text_box.clone().filter(|p| self.ctrl(p).is_some_and(|c| c.class == "CtrlTempoBox")) {
                if self.double_click(&p).is_none() || self.mods.alt {
                    committed.extend(self.tempo_press(&p));
                    return committed;
                }
                self.tap.reset();
            }
        }
        // `optSingleClickEdit="false"`: a double click edits; a single
        // press goes to the control underneath (e.g. a mixer strip).
        let candidate = text_box.clone();
        let text_box = text_box.filter(|p| button != MouseButton::Left || self.ctrl(p).is_some_and(|c| c.attr_bool("optSingleClickEdit", true)) || self.double_click(p).is_some());
        // The press passed through: keep it as the text box's first click.
        let deferred = if text_box.is_none() { candidate } else { None };
        if let Some(p) = text_box {
            if button == MouseButton::Left {
                // [re:d6bcf8]: the h×h
                // search icon at the left opens the search menu (reported
                // as `Pressed`), the clear icon at the right empties the
                // text and commits it.
                if let Some((ox, _)) = self.ctrl(&p).filter(|c| c.class == "CtrlSearchBox").map(|_| self.origin(&p)) {
                    let (w, h, name) = self.ctrl(&p).map(|c| (c.rect.w as f32, c.rect.h as f32, c.name.clone())).unwrap_or_default();
                    let lx = x - ox as f32;
                    if lx < h {
                        committed.push(UiEvent::Pressed { path: p, name });
                        return committed;
                    }
                    if lx >= w - h && self.ctrl(&p).is_some_and(|c| !c.text.is_empty()) {
                        if let Some(c) = self.ctrl_mut(&p) {
                            c.text.clear();
                        }
                        self.dirty = true;
                        committed.push(UiEvent::TextCommitted { path: p, name, text: String::new() });
                        return committed;
                    }
                }
                // The press also counts as the first of a double click
                // in the box.
                self.last_press = Some((p.clone(), std::time::Instant::now()));
                self.start_edit(p);
                return committed;
            }
        }
        // `dragable` value boxes (control attribute, else style; [re:4ad8c8]):
        // a single press starts a drag that changes the value.
        if button == MouseButton::Left {
            // [re:a83c51]: second-generation boxes drag unless
            // `optCanBeDragged="false"`.
            let dragable = |a: &App, c: &Ctrl| a.opt_bool(c, "dragable") || (a.v2_controls && c.attr_bool("optCanBeDragged", true));
            if let Some((p, v0)) = deferred.as_ref().and_then(|p| self.ctrl(p).filter(|c| c.class == "CtrlValueBox" && dragable(self, c)).map(|c| (p.clone(), c.value))) {
                self.press_mods = self.mods;
                self.press_at = (x, y);
                self.dragging = false;
                self.drag_left = false;
                self.pressed = Some((p.clone(), x, y, v0));
                self.last_press = Some((p, std::time::Instant::now()));
                self.dirty = true;
                return committed;
            }
        }
        let more = self.mouse_down_inner(button);
        committed.extend(more);
        if let Some(p) = deferred {
            self.last_press = Some((p, std::time::Instant::now()));
        }
        committed
    }

    /// A control option: the control's attribute, else its style's.
    fn opt_bool(&self, c: &Ctrl, k: &str) -> bool {
        let st = if self.skin.styles.styles.contains_key(&c.style) { c.style.as_str() } else { "ApplicationStyle" };
        crate::render::opt_bool(&self.skin.styles, st, c, k, false)
    }

    /// Whether the keys go to a list: the last press was in one of
    /// [`App::key_lists`] and no text box is being edited.
    pub fn list_keys(&self) -> bool {
        self.list_pressed && !self.is_editing()
    }

    fn mouse_down_inner(&mut self, button: MouseButton) -> Vec<UiEvent> {
        let (x, y) = self.mouse;
        if self.menu.is_none() {
            let hit = self.hit(x, y);
            self.list_pressed = (0..=hit.len()).any(|n| self.ctrl(&hit[..n]).is_some_and(|c| self.key_lists.contains(&c.overload.as_str())));
        }
        if button == MouseButton::Left {
            self.press_at = (x, y);
            self.dragging = false;
            self.drag_left = false;
        }
        self.cascade = None;
        // A press in a menu a sub menu cascades from: on the sub menu's
        // item nothing, elsewhere the sub menus close first.
        if let Some((level, item)) = self.menu_level_at(x, y) {
            if let Some(m) = self.menu.as_ref().filter(|m| level < m.level()) {
                if item.is_some() && m.parents[level].hover == item {
                    return Vec::new();
                }
                self.close_menus_after(level);
            }
        }
        if let Some(mut m) = self.menu.take() {
            if let Some((i, v)) = m.item_at(x, y).and_then(|i| m.slider_at(i, x).map(|v| (i, v))) {
                m.items[i] = crate::menu::slider_item(v);
                let anchor = m.anchor.clone();
                self.menu = Some(m);
                self.menu_slider = Some(i);
                return vec![UiEvent::MenuSlider { anchor, index: i, value: v }];
            }
            self.menu_drag_from = None;
            self.menu_press = None;
            self.menu = Some(m);
            // A press outside every open menu closes them.
            let Some((level, item)) = self.menu_level_at(x, y) else {
                self.menu = None;
                return Vec::new();
            };
            let Some(i) = item else { return Vec::new() };
            // [re:9c68e5]: second-generation items are picked by the
            // release over the item pressed.
            if self.v2_controls {
                self.menu_press = (button == MouseButton::Left).then_some((level, i));
                return Vec::new();
            }
            return self.menu_pick(level, i);
        }
        let hit = self.hit(x, y);
        // A press on a scroll container bar's track pages; the thumb drags.
        if button == MouseButton::Left {
            if let Some(axis) = self.ctrl(&hit).and_then(|c| c.attr(crate::scroll::BAR)).map(str::to_string) {
                let (ox, oy) = self.origin(&hit);
                let at = if axis == "h" { x as i32 - ox } else { y as i32 - oy };
                let paged = hit.split_last().and_then(|(_, p)| self.ctrl_mut(p)).is_some_and(|c| crate::scroll::page(c, &axis, at));
                if paged {
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if let Some(p) = self.stepper_at(&hit).filter(|_| button == MouseButton::Left) {
            // Upper half steps up, lower half down.
            let (_, oy) = self.origin(&p);
            let h = self.ctrl(&p).map(|c| c.rect.h as f32).unwrap_or(0.0);
            let dir = if y - (oy as f32) < h / 2.0 { 1.0 } else { -1.0 };
            return self.step(&p, dir);
        }
        // [re:d45123]: a click clears the clip latches.
        if button == MouseButton::Left {
            if let Some(n) = (0..=hit.len()).rev().find(|&n| self.ctrl(&hit[..n]).is_some_and(|c| c.class == "CtrlMultiChannelDBMeter")) {
                let p = hit[..n].to_vec();
                if let Some(c) = self.ctrl_mut(&p) {
                    for m in &mut c.meters {
                        m.clip = false;
                    }
                }
                self.dirty = true;
                return Vec::new();
            }
        }
        // [re:8582ad]: capture, resize
        // cursor, remember the pointer.
        if button == MouseButton::Left && self.ctrl(&hit).is_some_and(|c| c.class == "CtrlWindowSizer") {
            let ui = self.ui_scale.max(0.25);
            self.sizer_drag = Some((x * ui, y * ui));
            self.cursor = crate::cursor::Cursor::ResizeNwse;
            return Vec::new();
        }
        // [re:e58107] bar: a press starts a drag, a double click
        // inverts the collapse state.
        if button == MouseButton::Left {
            if let Some(c) = self.ctrl(&hit) {
                let (ox, oy) = self.origin(&hit);
                if crate::splitter::on_bar(c, x as i32 - ox, y as i32 - oy) {
                    if crate::splitter::locked(c) {
                        return Vec::new();
                    }
                    let start = crate::splitter::position(c);
                    if let Some(UiEvent::DoubleClicked { .. }) = self.double_click(&hit) {
                        self.split_drag = None;
                        let Some(c) = self.ctrl_mut(&hit) else { return Vec::new() };
                        let to = crate::splitter::invert_collapse(c);
                        self.splits.retain(|a| a.path != hit);
                        self.splits.push(crate::splitter::Anim { path: hit, from: start, to, start: std::time::Instant::now() });
                        return Vec::new();
                    }
                    self.press_at = (x, y);
                    self.split_drag = Some((hit, start));
                    return Vec::new();
                }
            }
        }
        // [re:cd7d95]: the panel itself
        // under the pointer, inside its header.
        if button == MouseButton::Left && self.ctrl(&hit).is_some_and(|c| c.class == "CtrlCollapsePanel") {
            if let Some(UiEvent::DoubleClicked { .. }) = self.double_click(&hit) {
                let (ox, oy) = self.origin(&hit);
                let c = self.ctrl(&hit).expect("hit");
                let h = crate::collapse::header(c);
                let (lx, ly) = (x as i32 - ox, y as i32 - oy);
                if lx >= h.x && lx < h.x + h.w && ly >= h.y && ly < h.y + h.h {
                    let iconic = !crate::collapse::is_iconic(c);
                    return self.fold(&hit, iconic);
                }
            }
            return Vec::new();
        }
        let Some(path) = self.interactive(&hit) else {
            if let Some(p) = self.custom(&hit) {
                let kind = if button == MouseButton::Left { MouseKind::Down } else { MouseKind::RightDown };
                let mut out = vec![self.custom_event(p.clone(), kind)];
                if button == MouseButton::Right {
                    self.custom_right = Some(p.clone());
                }
                if button == MouseButton::Left {
                    self.custom_pressed = Some(p.clone());
                    if let Some(d) = self.double_click(&p) {
                        out.push(d);
                    }
                }
                return out;
            }
            // A right press on a plain panel (the right mouse down of the
            // panel under the pointer, e.g. an effect panel's background).
            if button == MouseButton::Right && !hit.is_empty() {
                let name = self.ctrl(&hit).map(|c| c.name.clone()).unwrap_or_default();
                return vec![UiEvent::RightClicked { path: hit, name }];
            }
            return Vec::new();
        };
        let double = if button == MouseButton::Left { self.double_click(&path) } else { None };
        // [re:9e4f27]: the second press of a double click reaches only the
        // control's double-click handler; knobs and sliders have none, so
        // it starts no drag.
        if self.v2_controls && double.is_some() && self.ctrl(&path).is_some_and(|c| matches!(c.class.as_str(), "CtrlKnob" | "CtrlTransmodKnob" | "CtrlSlider" | "CtrlTransmodSlider")) {
            return double.into_iter().collect();
        }
        let mut out = self.press_control(path, button);
        out.extend(double);
        out
    }

    /// Start folding (`iconic`) or unfolding the
    /// collapse panel at `path`; [`App::animate`] runs it.
    pub fn fold(&mut self, path: &[usize], iconic: bool) -> Vec<UiEvent> {
        let Some(c) = self.ctrl_mut(path) else { return Vec::new() };
        if iconic {
            crate::collapse::store_full(c);
        }
        let (from, to) = (c.rect, crate::collapse::target_rect(c, iconic));
        self.folds.retain(|a| a.path != path);
        self.folds.push(crate::collapse::Anim {
            path: path.to_vec(),
            from,
            to,
            ms: crate::collapse::ANIM_MS,
            curve: crate::collapse::curve,
            end: crate::collapse::AnimEnd::Fold(iconic),
            start: std::time::Instant::now(),
        });
        vec![UiEvent::Collapse { path: path.to_vec(), iconic, end: false }]
    }

    /// Fold / unfold at once (start and end
    /// notifications).
    pub fn set_iconic(&mut self, path: &[usize], iconic: bool) -> Vec<UiEvent> {
        let Some(c) = self.ctrl_mut(path) else { return Vec::new() };
        if crate::collapse::is_iconic(c) == iconic {
            return Vec::new();
        }
        if iconic {
            crate::collapse::store_full(c);
        }
        crate::collapse::set_iconic(c, iconic);
        self.restack_parent(path);
        self.dirty = true;
        vec![UiEvent::Collapse { path: path.to_vec(), iconic, end: false }, UiEvent::Collapse { path: path.to_vec(), iconic, end: true }]
    }

    /// Animated rect change (to, ms, curve, end): move the control at
    /// `path` from `from`; [`App::animate`] reports `UiEvent::Animated` with
    /// `tag` at the end.
    pub fn animate_rect(&mut self, path: &[usize], from: crate::ctrl::Rect, to: crate::ctrl::Rect, ms: f32, curve: fn(f32) -> f32, tag: u32) {
        if let Some(c) = self.ctrl_mut(path) {
            c.set_rect(from);
        }
        self.folds.retain(|a| a.path != path);
        self.folds.push(crate::collapse::Anim { path: path.to_vec(), from, to, ms, curve, end: crate::collapse::AnimEnd::Tag(tag), start: std::time::Instant::now() });
        self.dirty = true;
    }

    /// Whether the control at `path` draws over everything else in the
    /// window, as itself: its top-level panel is the topmost one shown, and
    /// it and its panels are shown at full alpha, enabled.
    fn slides_on_top(&self, path: &[usize]) -> bool {
        if path.is_empty() {
            return false;
        }
        let mut c = &self.root;
        for &i in path {
            let Some(k) = c.children.get(i) else { return false };
            // Siblings draw by zorder, then in order: none after it, and
            // no panel that draws its children itself.
            if c.class == "CtrlLabeller" || c.children.iter().enumerate().any(|(j, s)| j != i && s.visible && (s.zorder, j) > (k.zorder, i)) {
                return false;
            }
            if !k.visible || !k.enabled || k.attr_f32("alpha", 1.0) != 1.0 {
                return false;
            }
            c = k;
        }
        true
    }

    fn restack_parent(&mut self, path: &[usize]) {
        if let Some(p) = path.split_last().and_then(|(_, p)| self.ctrl_mut(p)) {
            crate::collapse::restack(p);
        }
    }

    /// Advance running folds ([re:f41060]); finished
    /// ones set the state and report their end.
    pub fn animate(&mut self) -> Vec<UiEvent> {
        let now = std::time::Instant::now();
        if self.tooltip.as_ref().is_some_and(|t| now >= t.hide_at) {
            self.hide_tooltip();
        }
        if let Some(t) = self.tooltip.as_mut().filter(|t| t.pending.is_some_and(|(at, _)| now >= at)) {
            t.pending = None;
            let d = t.damage();
            self.invalidate_rect(d);
        }
        if let Some(last) = self.menu_tick.replace(now) {
            self.scroll_menu_at_arrow(now.duration_since(last).as_secs_f32().min(0.1));
        }
        let mut out = self.animate_splits();
        if self.folds.is_empty() {
            return out;
        }
        let now = std::time::Instant::now();
        // A moving control (a sliding dialog) repaints where it was and
        // where it goes, not the whole window; a fold restacks its
        // siblings, so the whole window repaints.
        let mut full = false;
        for a in std::mem::take(&mut self.folds) {
            let t = now.duration_since(a.start).as_secs_f32() * 1000.0 / a.ms;
            let done = t >= 1.0;
            let r = crate::collapse::lerp_rect(a.from, a.to, (a.curve)(t.min(1.0)));
            let before = self.abs_rect(&a.path);
            let Some(c) = self.ctrl_mut(&a.path) else { continue };
            c.set_rect(r);
            match a.end {
                crate::collapse::AnimEnd::Fold(iconic) => {
                    full = true;
                    if done {
                        c.set_attr("iconic", if iconic { "1" } else { "0" }.into());
                        out.push(UiEvent::Collapse { path: a.path.clone(), iconic, end: true });
                    }
                    self.restack_parent(&a.path);
                }
                crate::collapse::AnimEnd::Tag(tag) => {
                    let after = self.abs_rect(&a.path);
                    self.slid.push((a.path.clone(), before));
                    self.slid.push((a.path.clone(), after));
                    if done {
                        out.push(UiEvent::Animated { path: a.path.clone(), tag });
                    }
                }
            }
            if !done {
                self.folds.push(a);
            }
        }
        if full {
            self.dirty = true;
        }
        out
    }

    /// [re:d703b9]: the pointer's travel in
    /// screen pixels is added to the root's (unscaled) size; an axis below
    /// the minimum keeps its size and its anchor. The editor's resize handler then
    /// asks the host for the size × scale (at least 1150×650); the window
    /// follows through [`App::resize_request`].
    fn sizer_move(&mut self, x: f32, y: f32) {
        let Some((ax, ay)) = self.sizer_drag else { return };
        self.cursor = crate::cursor::Cursor::ResizeNwse;
        let ui = self.ui_scale.max(0.25);
        let (sx, sy) = (x * ui, y * ui);
        let (w, h) = self.size();
        let (mut nw, mut nh) = (w + (sx - ax).round() as i32, h + (sy - ay).round() as i32);
        let (mut nax, mut nay) = (sx, sy);
        if nw < MIN_WINDOW.0 {
            nw = w;
            nax = ax;
        }
        if nh < MIN_WINDOW.1 {
            nh = h;
            nay = ay;
        }
        if self.sizer_drag.is_some() {
            self.sizer_drag = Some((nax, nay));
        }
        if (nw, nh) != (w, h) {
            self.resize(nw, nh);
            self.resize_request = true;
        }
    }

    /// Whether the window sizer is being dragged (live resizing).
    pub fn live_resizing(&self) -> bool {
        self.sizer_drag.is_some()
    }

    /// [re:9d17dc] / mouse up: the bar
    /// follows the pointer's travel since the press, clamped (draggable
    /// splitters only).
    fn split_move(&mut self, path: &[usize], start: i32, x: f32, y: f32, end: bool) -> Vec<UiEvent> {
        let (px, py) = self.press_at;
        let Some(c) = self.ctrl_mut(path) else { return Vec::new() };
        if !crate::splitter::draggable(c) {
            return Vec::new();
        }
        let delta = if crate::splitter::vertical(c) { y - py } else { x - px };
        let pos = crate::splitter::clamp(c, start + delta.round() as i32);
        crate::splitter::set_position(c, pos);
        self.dirty = true;
        vec![UiEvent::Split { path: path.to_vec(), pos, end }]
    }

    /// Splitter position animations (250 ms Linear, floored steps).
    fn animate_splits(&mut self) -> Vec<UiEvent> {
        let now = std::time::Instant::now();
        let mut out = Vec::new();
        for a in std::mem::take(&mut self.splits) {
            let t = (now.duration_since(a.start).as_secs_f32() * 1000.0 / crate::splitter::ANIM_MS).min(1.0);
            let pos = a.from + ((a.to - a.from) as f32 * t).floor() as i32;
            let Some(c) = self.ctrl_mut(&a.path) else { continue };
            crate::splitter::set_position(c, pos);
            self.dirty = true;
            let done = t >= 1.0;
            out.push(UiEvent::Split { path: a.path.clone(), pos, end: done });
            if !done {
                self.splits.push(a);
            }
        }
        out
    }

    /// Files from outside the window over (`x`, `y`), or dropped there.
    pub fn files(&mut self, x: f32, y: f32, files: Vec<std::path::PathBuf>, dropped: bool) -> Vec<UiEvent> {
        self.mouse = (x, y);
        let to = self.hit(x, y);
        self.dirty = true;
        vec![UiEvent::Files { to, files, x, y, dropped }]
    }

    /// A `DoubleClicked` when `path` was pressed within [`DOUBLE_CLICK`].
    fn double_click(&mut self, path: &[usize]) -> Option<UiEvent> {
        let now = std::time::Instant::now();
        let dbl = self.last_press.as_ref().is_some_and(|(p, t)| p == path && now.duration_since(*t) < DOUBLE_CLICK);
        if dbl {
            self.last_press = None;
            let name = self.ctrl(path).map(|c| c.name.clone()).unwrap_or_default();
            return Some(UiEvent::DoubleClicked { path: path.to_vec(), name });
        }
        self.last_press = Some((path.to_vec(), now));
        None
    }

    fn press_control(&mut self, path: Vec<usize>, button: MouseButton) -> Vec<UiEvent> {
        let (x, y) = self.mouse;
        if button != MouseButton::Left {
            let name = self.ctrl(&path).map(|c| c.name.clone()).unwrap_or_default();
            return vec![UiEvent::RightClicked { path, name }];
        }
        let mut out = Vec::new();
        // The drag keeps the press's transmod cursor (as on mouse down);
        // with a source selected a press on the centre / main track edits
        // the primary (base) value, the ring / strip the depth.
        let mut primary = false;
        // [re:081d3e] / [re:654080]: option on the centre / main track of a
        // modulated control moves the base alone (mode 1, the end stays).
        let mut keep_end = None;
        if let Some(c) = self.ctrl(&path) {
            let (ox, oy) = self.origin(&path);
            if let Some(cur) = crate::cursor::transmod(c, x - ox as f32, y - oy as f32, self.mods.alt) {
                primary = c.attr("editingDepth") == Some("true") && cur != crate::cursor::Cursor::image("TransmodSecondary");
                if self.v2_controls && primary && cur == crate::cursor::Cursor::image("TransmodPrimary") {
                    keep_end = Some(c.attr_f32("baseValue", c.value) + c.value * 2.0 - 1.0);
                }
                self.cursor = cur;
            }
        }
        let local = {
            let (ox, oy) = self.origin(&path);
            (x - ox as f32, y - oy as f32)
        };
        let v2 = self.v2_controls;
        let Some(c) = self.ctrl_mut(&path) else { return out };
        out.push(UiEvent::Pressed { path: path.clone(), name: c.name.clone() });
        let v0 = if primary {
            c.set_attr("dragPart", "primary".into());
            if let Some(end) = keep_end {
                c.set_attr("dragEnd", end.to_string());
            }
            c.attr_f32("baseValue", c.value)
        } else if c.class == "CtrlRangeSlider" {
            // The handle nearer the press (the high one when they meet and
            // the press is above them).
            let (lo, hi) = crate::render::range_values(c);
            let (w, h) = (c.rect.w as f32, c.rect.h as f32);
            let at = if w < h { 1.0 - (local.1 - w / 2.0) / (h - w).max(1.0) } else { (local.0 - h / 2.0) / (w - h).max(1.0) };
            let low = (at - lo).abs() < (at - hi).abs() || ((at - lo).abs() == (at - hi).abs() && at < lo);
            c.set_attr("dragPart", if low { "low" } else { "high" }.into());
            if low { lo } else { hi }
        } else {
            c.value
        };
        // [re:e72b4d]: second-generation popup buttons open on the press.
        if v2 && c.class == "CtrlPopupButton" {
            out.push(UiEvent::Clicked { path: path.clone(), name: c.name.clone(), id: c.id, on: c.on });
        }
        if c.class == "CtrlButton" && c.attr_bool("optSendOnMouseDown", false) {
            let momentary = c.attr_bool("optIsMomentary", false);
            if !momentary {
                c.on = !c.on;
            }
            out.push(UiEvent::Clicked { path: path.clone(), name: c.name.clone(), id: c.id, on: c.on });
        }
        if c.attr_bool("optIsMomentary", false) {
            c.on = true;
        }
        let mut v0 = v0;
        // [re:1b8f6c]: a plain slider pressed off its thumb jumps there.
        let slider = c.class == "CtrlSlider";
        if self.v2_controls && slider {
            let portion = self.ctrl(&path).map(|c| self.opt_num(c, "realSliderPortion", 1.0)).unwrap_or(1.0);
            let Some(c) = self.ctrl(&path) else { return out };
            let (w, h) = (c.rect.w, c.rect.h);
            if !crate::v2ctl::on_slider_thumb(w, h, portion, c.value, local.0, local.1) {
                v0 = crate::v2ctl::slider_point(w, h, local.0, local.1);
                self.v2_set(&path, v0, false, &mut out);
            }
        }
        self.press_mods = self.mods;
        self.pressed = Some((path, x, y, v0));
        self.dirty = true;
        out
    }

    pub fn mouse_up(&mut self, button: MouseButton) -> Vec<UiEvent> {
        self.damage_only(|a| {
            let picked = a.menu_release(button);
            let mut out = a.mouse_up_events(button);
            out.splice(0..0, picked);
            out
        })
    }

    /// [re:9c68e5]: a left release over an item of the open menu picks it
    /// when the press went down on that item, or when the menu appeared
    /// during this press ([re:e72b4d]) and the pointer was dragged onto
    /// the item; elsewhere the menu stays open. Slider items keep their
    /// press-and-drag handling. [`App::v2_controls`] only.
    fn menu_release(&mut self, button: MouseButton) -> Option<UiEvent> {
        let left = button == MouseButton::Left && !self.ctrl_press;
        if !left {
            return None;
        }
        self.left_held = false;
        let (pressed_on, from) = (self.menu_press.take(), self.menu_drag_from.take());
        if !self.v2_controls || self.menu_slider.is_some() {
            return None;
        }
        let (x, y) = self.mouse;
        let (level, i) = self.menu_level_at(x, y)?;
        let i = i?;
        let m = self.menu.as_ref()?;
        if level == m.level() && m.slider_at(i, x).is_some() {
            return None;
        }
        // The item whose sub menu is open picks nothing.
        if level < m.level() && m.parents[level].hover == Some(i) {
            return None;
        }
        let dragged = from.is_some_and(|(px, py)| (x - px).hypot(y - py) >= DRAG_THRESHOLD);
        if pressed_on != Some((level, i)) && !dragged {
            return None;
        }
        self.cascade = None;
        self.menu_pick(level, i).pop()
    }

    fn mouse_up_events(&mut self, button: MouseButton) -> Vec<UiEvent> {
        let button = if std::mem::take(&mut self.ctrl_press) && button == MouseButton::Left { MouseButton::Right } else { button };
        if self.menu_slider.take().is_some() {
            return Vec::new();
        }
        if button != MouseButton::Left {
            return self.custom_right.take().map(|p| vec![self.custom_event(p, MouseKind::Up)]).unwrap_or_default();
        }
        if std::mem::take(&mut self.edit_drag) {
            return Vec::new();
        }
        self.hide_tooltip_delayed();
        let (x, y) = self.mouse;
        if self.sizer_drag.take().is_some() {
            self.sizer_move(x, y);
            return Vec::new();
        }
        if let Some((path, start)) = self.split_drag.take() {
            self.cursor = crate::cursor::Cursor::Arrow;
            return self.split_move(&path, start, x, y, true);
        }
        if std::mem::take(&mut self.dragging) {
            self.cursor = crate::cursor::Cursor::Arrow;
        }
        if let Some(p) = self.custom_pressed.take() {
            // The drop first: the source still knows what it was dragging.
            let mut out: Vec<UiEvent> = self.drop_event(&p).into_iter().collect();
            out.push(self.custom_event(p, MouseKind::Up));
            return out;
        }
        let Some((path, ..)) = self.pressed.take() else { return Vec::new() };
        if let Some(c) = self.ctrl_mut(&path) {
            c.remove_attr("dragPart");
            c.remove_attr("dragEnd");
        }
        let inside = self.hit(x, y).starts_with(&path);
        let mut out = Vec::new();
        if !inside {
            out.extend(self.drop_event(&path));
        }
        let parent_path = path[..path.len().saturating_sub(1)].to_vec();
        let v2 = self.v2_controls;
        let Some(c) = self.ctrl_mut(&path) else { return out };
        // `springTo`: a knob that goes back there when it is let go.
        if let Some(v) = c.attr("springTo").and_then(|v| v.parse().ok()) {
            c.value = v;
        }
        let momentary = c.attr_bool("optIsMomentary", false);
        if matches!(c.class.as_str(), "CtrlButton" | "CtrlPopupButton" | "CtrlDisclosureButton") {
            if momentary {
                c.on = false;
            }
            if inside && !c.attr_bool("optSendOnMouseDown", false) && !(v2 && c.class == "CtrlPopupButton") {
                if !momentary && c.class != "CtrlPopupButton" {
                    c.on = !c.on;
                }
                let ev = UiEvent::Clicked { path: path.clone(), name: c.name.clone(), id: c.id, on: c.on };
                out.push(ev);
                self.radio_select(&parent_path, &path);
            }
        }
        self.dirty = true;
        out
    }

    /// A mouse button is held on a control (pressed, not yet released):
    /// panels can leave costly follow-up work for the release.
    pub fn pressing(&self) -> bool {
        self.pressed.is_some() || self.custom_pressed.is_some()
    }

    /// The OS took the drag over: forget the press (no release follows).
    pub fn end_press(&mut self) {
        self.dragging = false;
        self.custom_pressed = None;
        self.pressed = None;
        self.cursor = crate::cursor::Cursor::Arrow;
        self.dirty = true;
    }

    /// A `Dropped` when the press on `from` travelled past the drag
    /// threshold and was released outside it.
    fn drop_event(&self, from: &[usize]) -> Option<UiEvent> {
        let (x, y) = self.mouse;
        let (x0, y0) = self.press_at;
        if (x - x0).hypot(y - y0) < DRAG_THRESHOLD {
            return None;
        }
        let to = self.hit(x, y);
        if to.starts_with(from) {
            return None;
        }
        Some(UiEvent::Dropped { from: from.to_vec(), to, x, y })
    }

    /// [re:a4268c]: selecting one child button deselects the others.
    fn radio_select(&mut self, parent: &[usize], chosen: &[usize]) {
        let Some(p) = self.ctrl_mut(parent) else { return };
        if p.class != "CtrlButtonGroup" {
            return;
        }
        let idx = *chosen.last().unwrap();
        for (i, ch) in p.children.iter_mut().enumerate() {
            if ch.class == "CtrlButton" {
                ch.on = i == idx;
            }
        }
    }

    /// Render the current tree at `scale` (physical pixels per point).
    pub fn render(&mut self, scale: f32) -> tiny_skia::Pixmap {
        self.render_with(scale, None)
    }

    /// A complete fresh frame.
    pub fn render_with(&mut self, scale: f32, custom: Option<&dyn crate::render::CustomDraw>) -> tiny_skia::Pixmap {
        self.dirty = true;
        self.render_frame_with(scale, custom).clone()
    }

    /// The control at `path` in root coordinates.
    pub fn abs_rect(&self, path: &[usize]) -> crate::ctrl::Rect {
        let (x, y) = self.origin(path);
        let (w, h) = self.ctrl(path).map(|c| (c.rect.w, c.rect.h)).unwrap_or((0, 0));
        crate::ctrl::Rect::new(x, y, w, h)
    }

    /// Repaint `r` (root coordinates) on the next frame.
    pub fn invalidate_rect(&mut self, r: crate::ctrl::Rect) {
        if r.w > 0 && r.h > 0 {
            self.damage.push(r);
        }
    }

    /// The tree's drawable state, to repaint only what changes until
    /// [`App::invalidate_changes`].
    pub fn marks(&self) -> Marks {
        // A labeller draws its children's names next to them: a child's
        // change repaints the labeller too.
        fn walk(c: &Ctrl, x: i32, y: i32, label: Option<crate::ctrl::Rect>, out: &mut Vec<(u64, crate::ctrl::Rect)>) {
            let r = crate::ctrl::Rect::new(x, y, c.rect.w, c.rect.h);
            out.push((c.draw_hash(), label.map_or(r, |l| l.union(&r))));
            let label = (c.class == "CtrlLabeller").then_some(r);
            for k in &c.children {
                walk(k, x + k.rect.x, y + k.rect.y, label, out);
            }
        }
        let mut v = Vec::with_capacity(self.marks_len.get());
        walk(&self.root, self.root.rect.x, self.root.rect.y, None, &mut v);
        self.marks_len.set(v.len());
        Marks(v)
    }

    /// Repaint the controls whose drawable state changed since `before`
    /// (where they were and where they are), and the custom-drawn areas,
    /// which draw from the application's model. A changed tree shape
    /// repaints everything.
    pub fn invalidate_changes(&mut self, before: &Marks) {
        self.invalidate_changes_with(before, None);
    }

    /// [`App::invalidate_changes`], the custom-drawn controls repainted
    /// only when `custom` (the drawer frames are drawn with) now draws them
    /// differently from what the frame shows.
    pub fn invalidate_changes_with(&mut self, before: &Marks, custom: Option<&dyn crate::render::CustomDraw>) {
        if !self.invalidate_tree_changes(before) {
            return;
        }
        for r in self.custom_rects.clone() {
            self.invalidate_rect(r);
        }
        let scale = self.frame.as_ref().map(|(s, _)| *s);
        for i in 0..self.custom_marks.len() {
            let changed = match (custom, scale, self.custom_marks[i].1) {
                (Some(cd), Some(s), Some(k)) => crate::render::replay_custom(&self.skin.styles, &mut self.fonts, &self.root, s, cd, &self.custom_marks[i].0) != Some(k),
                _ => true,
            };
            if changed {
                let r = self.abs_rect(&self.custom_marks[i].0.clone());
                self.invalidate_rect(r);
            }
        }
    }

    /// Fingerprint again the custom-drawn controls a repaint of `rects`
    /// (all: `None`) drew, as the frame now shows them.
    fn refresh_custom_marks(&mut self, scale: f32, custom: Option<&dyn crate::render::CustomDraw>, rects: Option<&[crate::ctrl::Rect]>) {
        for i in 0..self.custom_marks.len() {
            let path = self.custom_marks[i].0.clone();
            if rects.is_some_and(|rs| {
                let a = self.abs_rect(&path);
                !rs.iter().any(|r| r.intersects(&a))
            }) {
                continue;
            }
            self.custom_marks[i].1 = custom.and_then(|cd| crate::render::replay_custom(&self.skin.styles, &mut self.fonts, &self.root, scale, cd, &path));
        }
    }

    /// Add to `damage` each custom-drawn control marked `optRepaintWhole`
    /// that it touches but does not cover and whose drawing differs from
    /// what the frame shows: a repaint of only part of it would show the new
    /// drawing there and the old one beside it, and the frame would then
    /// count as showing the new one. Controls that invalidate only the part
    /// they change themselves (a playhead column) leave the option off.
    fn widen_custom_damage(&mut self, scale: f32, custom: Option<&dyn crate::render::CustomDraw>, damage: &mut Vec<crate::ctrl::Rect>) {
        let covers = |r: &crate::ctrl::Rect, a: &crate::ctrl::Rect| r.x <= a.x && r.y <= a.y && r.x + r.w >= a.x + a.w && r.y + r.h >= a.y + a.h;
        loop {
            let mut grew = false;
            for i in 0..self.custom_marks.len() {
                if !self.ctrl(&self.custom_marks[i].0).is_some_and(|c| c.attr("optRepaintWhole") == Some("true")) {
                    continue;
                }
                let a = self.abs_rect(&self.custom_marks[i].0.clone());
                if a.w <= 0 || a.h <= 0 || !damage.iter().any(|r| r.intersects(&a)) || damage.iter().any(|r| covers(r, &a)) {
                    continue;
                }
                let changed = match (custom, self.custom_marks[i].1) {
                    (Some(cd), Some(k)) => crate::render::replay_custom(&self.skin.styles, &mut self.fonts, &self.root, scale, cd, &self.custom_marks[i].0) != Some(k),
                    _ => true,
                };
                if changed {
                    damage.push(a);
                    grew = true;
                }
            }
            if !grew {
                return;
            }
        }
    }

    /// The controls part of [`App::invalidate_changes`]; false when the
    /// tree's shape changed (everything repaints).
    fn invalidate_tree_changes(&mut self, before: &Marks) -> bool {
        let after = self.marks();
        if after.0.len() != before.0.len() {
            self.dirty = true;
            return false;
        }
        // A control's outline can reach half a stroke past its rectangle.
        let pad = |r: crate::ctrl::Rect| crate::ctrl::Rect::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2);
        for (a, b) in after.0.iter().zip(&before.0) {
            if a.0 != b.0 {
                self.invalidate_rect(pad(b.1));
                self.invalidate_rect(pad(a.1));
            }
        }
        true
    }

    /// The rectangles waiting to be repainted (root coordinates).
    pub fn pending_damage(&self) -> &[crate::ctrl::Rect] {
        &self.damage
    }

    /// The frame the last [`App::render_frame_with`] drew.
    pub fn last_frame(&self) -> Option<&tiny_skia::Pixmap> {
        self.frame.as_ref().map(|(_, pm)| pm)
    }

    /// Something needs drawing.
    pub fn needs_redraw(&self) -> bool {
        self.dirty || !self.damage.is_empty() || !self.slid.is_empty() || self.menu != self.menu_drawn
    }

    /// The frame for the window: redrawn completely when `dirty` (or the
    /// size, scale or an open menu requires it), else only the damaged
    /// rectangles are repainted into the last frame.
    pub fn render_frame_with(&mut self, scale: f32, custom: Option<&dyn crate::render::CustomDraw>) -> &tiny_skia::Pixmap {
        let w = ((self.root.rect.w.max(1)) as f32 * scale).ceil() as u32;
        let h = ((self.root.rect.h.max(1)) as f32 * scale).ceil() as u32;
        let reusable = matches!(&self.frame, Some((s, pm)) if *s == scale && pm.width() == w && pm.height() == h);
        let mut damage = std::mem::take(&mut self.damage);
        let tip_shown = self.tooltip.as_ref().is_some_and(|t| t.visible());
        // Where the open menu goes, when it can be drawn over the pixels
        // beneath it (no tooltip on top, whole device pixels).
        let menu_at = self.menu.as_ref().filter(|_| !tip_shown).and_then(|m| {
            let r = menu_damage_rect(m);
            crate::device_rect(&self.root, scale, r).map(|d| (r, d))
        });
        // Where a partial repaint drew.
        let mut repainted = Vec::new();
        // Everything the frame shows differently, for presenting.
        let mut changed = Vec::new();
        let full = self.dirty || !reusable;
        // A control that only slid: over the kept pixels beneath it.
        let slid = std::mem::take(&mut self.slid);
        let path = slid.first().map(|(p, _)| p.clone()).filter(|p| slid.iter().all(|(q, _)| q == p));
        let over = path.filter(|p| !full && damage.is_empty() && self.menu.is_none() && self.menu_drawn.is_none() && !tip_shown && self.slides_on_top(p));
        if over.is_none() {
            self.slide_under = None;
            damage.extend(slid.iter().map(|(_, r)| *r));
        }
        if let (Some(path), Some((_, pm))) = (over, self.frame.as_mut()) {
            if !matches!(&self.slide_under, Some((p, s, u)) if *p == path && *s == scale && u.width() == w && u.height() == h) {
                self.slide_under = None;
                if let Some(mut u) = tiny_skia::Pixmap::new(w, h) {
                    let root = &mut self.root;
                    let hide = |root: &mut crate::ctrl::Ctrl, v: bool| {
                        let mut c = root;
                        for &i in &path {
                            c = &mut c.children[i];
                        }
                        c.visible = v;
                    };
                    hide(root, false);
                    crate::render_full_into(&self.skin, &mut self.fonts, &self.root, scale, custom, None, None, None, None, &mut u);
                    hide(&mut self.root, true);
                    self.slide_under = Some((path.clone(), scale, u));
                }
            }
            if let Some((_, _, under)) = &self.slide_under {
                let rects = merge_rects(slid.iter().map(|(_, r)| crate::device_aligned(&self.root, scale, *r)).collect());
                for &r in &rects {
                    crate::render_slid_over(&self.skin, &mut self.fonts, &self.root, scale, custom, under, pm, &path, r);
                }
                changed.extend_from_slice(&rects);
                repainted = rects;
                self.frame_damage = Some(changed);
                if !repainted.is_empty() {
                    self.refresh_custom_marks(scale, custom, Some(&repainted));
                }
                return &self.frame.as_ref().expect("frame").1;
            }
            damage.extend(slid.iter().map(|(_, r)| *r));
        }
        // A code-drawn panel the damage only partly covers repaints whole
        // when its drawing changed since the frame drew it.
        if !full && !damage.is_empty() {
            self.widen_custom_damage(scale, custom, &mut damage);
        }
        if full {
            let drawn = std::cell::RefCell::new(Vec::new());
            let paths = std::cell::RefCell::new(Vec::new());
            let tip = self.tooltip.as_ref().filter(|t| t.visible());
            // The menu is drawn after the pixels beneath it are kept.
            let menu = if menu_at.is_some() { None } else { self.menu.as_ref() };
            // The last frame's pixmap is redrawn when its size still fits.
            if !reusable {
                self.frame = tiny_skia::Pixmap::new(w.max(1), h.max(1)).map(|pm| (scale, pm));
            }
            if let Some((_, pm)) = self.frame.as_mut() {
                crate::render_full_into(&self.skin, &mut self.fonts, &self.root, scale, custom, menu, tip, Some(&drawn), Some(&paths), pm);
            }
            let (ox, oy) = (self.root.rect.x, self.root.rect.y);
            self.custom_rects = drawn.into_inner().into_iter().map(|r| crate::ctrl::Rect::new(r.x + ox, r.y + oy, r.w, r.h)).collect();
            self.custom_marks = paths.into_inner().into_iter().map(|p| (p, None)).collect();
            self.refresh_custom_marks(scale, custom, None);
            self.menu_under = None;
            if let (Some((r, d)), Some(m), Some((_, pm))) = (menu_at, self.menu.as_ref(), self.frame.as_mut()) {
                if let Some(mut under) = tiny_skia::Pixmap::new(d.2, d.3) {
                    crate::copy_device_rect(pm, &mut under, d, false);
                    crate::render_menu_over(&self.skin, &mut self.fonts, scale, m, &under, pm, r, d);
                    self.menu_under = Some((scale, r, under));
                }
            }
        } else if let Some((_, pm)) = self.frame.as_mut() {
            let menu_changed = self.menu != self.menu_drawn;
            let menu_rect = self.menu.as_ref().map(menu_damage_rect);
            // A menu that cannot go over kept pixels repaints as damage.
            if let (true, Some(r), None) = (menu_changed, menu_rect, menu_at) {
                damage.push(r);
            }
            // The menu the frame shows went away or moved: its rectangle
            // gets back the kept pixels beneath it, or repaints.
            if let Some(old) = self.menu_drawn.as_ref().filter(|_| menu_changed).map(menu_damage_rect) {
                if menu_rect != Some(old) {
                    let kept = self.menu_under.take().filter(|(s, u, _)| *s == scale && *u == old);
                    let d = crate::device_rect(&self.root, scale, old);
                    match (kept, d) {
                        (Some((_, _, mut under)), Some(d)) if menu_rect.is_none_or(|r| !r.intersects(&old)) && !damage.iter().any(|r| r.intersects(&old)) => {
                            crate::copy_device_rect(pm, &mut under, d, true);
                            changed.push(old);
                        }
                        _ => damage.push(old),
                    }
                }
            }
            // At a fractional scale, on the lines that fall on device pixels.
            let damage_rects = merge_rects(std::mem::take(&mut damage).into_iter().map(|r| crate::device_aligned(&self.root, scale, r)).collect());
            // Anything else repainted under the menu makes the kept pixels
            // stale.
            if self.menu_under.as_ref().is_some_and(|(_, u, _)| damage_rects.iter().any(|r| r.intersects(u))) {
                self.menu_under = None;
            }
            // The frame already shows what is beneath a new menu: nothing
            // repaints there and no menu was drawn in that place.
            let clean = menu_at.is_some_and(|(r, _)| !damage_rects.iter().any(|d| d.intersects(&r)) && self.menu_drawn.as_ref().is_none_or(|o| menu_damage_rect(o) != r));
            for &r in &damage_rects {
                crate::render_region(&self.skin, &mut self.fonts, &self.root, scale, custom, self.menu.as_ref(), self.tooltip.as_ref().filter(|t| t.visible()), pm, r);
            }
            changed.extend_from_slice(&damage_rects);
            repainted = damage_rects;
            if let (true, Some((r, d)), Some(m)) = (menu_changed, menu_at, self.menu.as_ref()) {
                let kept = self.menu_under.take().filter(|(s, u, _)| *s == scale && *u == r);
                let under = match kept {
                    Some((_, _, under)) => Some(under),
                    None if clean => tiny_skia::Pixmap::new(d.2, d.3).map(|mut u| {
                        crate::copy_device_rect(pm, &mut u, d, false);
                        u
                    }),
                    // The pixels beneath, drawn without the menu.
                    None => {
                        crate::render_region(&self.skin, &mut self.fonts, &self.root, scale, custom, None, None, pm, r);
                        repainted.push(r);
                        tiny_skia::Pixmap::new(d.2, d.3).map(|mut u| {
                            crate::copy_device_rect(pm, &mut u, d, false);
                            u
                        })
                    }
                };
                if let Some(under) = under {
                    crate::render_menu_over(&self.skin, &mut self.fonts, scale, m, &under, pm, r, d);
                    self.menu_under = Some((scale, r, under));
                }
                changed.push(r);
            }
        }
        self.frame_damage = if full { None } else { Some(changed) };
        self.menu_drawn = self.menu.clone();
        if !repainted.is_empty() {
            self.refresh_custom_marks(scale, custom, Some(&repainted));
        }
        self.dirty = false;
        &self.frame.as_ref().expect("frame").1
    }
}

/// What an open menu covers (its shadow included), root coordinates.
fn menu_damage_rect(m: &crate::menu::Menu) -> crate::ctrl::Rect {
    let b = m.bounds();
    crate::ctrl::Rect::new(b.x.floor() as i32 - 8, b.y.floor() as i32 - 8, (b.x + b.w).ceil() as i32 - b.x.floor() as i32 + 16, (b.y + b.h).ceil() as i32 - b.y.floor() as i32 + 16)
}

/// The drawable state of a control tree ([`App::marks`]).
pub struct Marks(Vec<(u64, crate::ctrl::Rect)>);

/// Overlapping or touching damage rectangles merged where that costs little
/// extra area (fewer tree walks).
fn merge_rects(mut v: Vec<crate::ctrl::Rect>) -> Vec<crate::ctrl::Rect> {
    let mut out: Vec<crate::ctrl::Rect> = Vec::new();
    while let Some(mut r) = v.pop() {
        let mut grew = true;
        while grew {
            grew = false;
            let mut i = 0;
            while i < v.len() {
                let o = v[i];
                let (x0, y0) = (r.x.min(o.x), r.y.min(o.y));
                let (x1, y1) = ((r.x + r.w).max(o.x + o.w), (r.y + r.h).max(o.y + o.h));
                let area = |w: i32, h: i32| w as i64 * h as i64;
                let touch = o.x <= r.x + r.w && r.x <= o.x + o.w && o.y <= r.y + r.h && r.y <= o.y + o.h;
                // Only when the bounding box adds little: scattered panels
                // would otherwise chain into one box over the window
                // (overlaps repainted twice give the same pixels).
                if touch && area(x1 - x0, y1 - y0) * 4 <= (area(r.w, r.h) + area(o.w, o.h)) * 5 {
                    r = crate::ctrl::Rect::new(x0, y0, x1 - x0, y1 - y0);
                    v.swap_remove(i);
                    grew = true;
                } else {
                    i += 1;
                }
            }
        }
        out.push(r);
    }
    out
}

/// Text of a stepper value: whole numbers for whole steps.
pub fn stepper_text(v: f32, step: f32) -> String {
    if step.fract() == 0.0 { format!("{}", v.round() as i64) } else { format!("{v:.2}") }
}

/// Where a menu of `size` asked for at `at` opens inside a window of
/// `window` size ([re:0e12f0]): one running off the bottom moves up to fit,
/// one running off the right moves to W − w − 2.
pub fn menu_origin(at: (f32, f32), size: (f32, f32), window: (f32, f32)) -> (f32, f32) {
    let (mut x, mut y) = at;
    if y + size.1 > window.1 {
        y = (window.1 - size.1).max(0.0);
    }
    if x + size.0 > window.0 {
        x = (window.0 - size.0 - 2.0).max(0.0);
    }
    (x, y)
}

/// Areas wider or taller than these are no buttons: a menu opened for one
/// opens at the pointer.
pub const MENU_ANCHOR_MAX_W: i32 = 300;
pub const MENU_ANCHOR_MAX_H: i32 = 100;

/// Whether a menu for `c` opens at the pointer rather than under it: a
/// large area, unless it is a popup button.
pub fn menu_at_pointer(c: &Ctrl) -> bool {
    c.class != "CtrlPopupButton" && (c.rect.w > MENU_ANCHOR_MAX_W || c.rect.h > MENU_ANCHOR_MAX_H)
}

/// A stock control class that takes the pointer itself (buttons, knobs,
/// sliders, scroll bars).
pub fn stock_interactive(class: &str) -> bool {
    matches!(
        class,
        "CtrlButton" | "CtrlPopupButton" | "CtrlKnob" | "CtrlTransmodKnob" | "CtrlSlider" | "CtrlTransmodSlider" | "CtrlPanSlider" | "CtrlRangeSlider" | "CtrlDisclosureButton" | "CtrlScrollBar"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press picks the nearer handle of a range slider; the drag moves
    /// only that one and keeps it on its side of the other.
    #[test]
    fn range_sliders_drag_the_nearer_handle() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let mut slider = Ctrl { class: "CtrlRangeSlider".into(), name: "Cut".into(), rect: crate::ctrl::Rect::new(10, 10, 119, 19), visible: true, enabled: true, ..Ctrl::default() };
        slider.set_attr("valueLow", "0.2".into());
        slider.set_attr("valueHigh", "0.8".into());
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 200, 100), visible: true, enabled: true, children: vec![slider], ..Ctrl::default() };
        let mut app = App::new(skin, root);
        let get = |app: &App, k: &str| app.ctrl(&[0]).unwrap().attr_f32(k, -1.0);
        // Near the low handle (x 10 + 9.5 + 0.2 × 100).
        app.mouse_move(40.0, 19.0);
        app.mouse_down(MouseButton::Left);
        let ev = app.mouse_move(60.0, 19.0);
        assert!(ev.iter().any(|e| matches!(e, UiEvent::ValueChanged { name, .. } if name == "Cut")));
        assert!((get(&app, "valueLow") - 0.4).abs() < 1e-4);
        assert!((get(&app, "valueHigh") - 0.8).abs() < 1e-4);
        // Past the high handle: stops there.
        app.mouse_move(190.0, 19.0);
        assert!((get(&app, "valueLow") - 0.8).abs() < 1e-4);
        app.mouse_up(MouseButton::Left);
        // Near the high handle.
        app.mouse_move(100.0, 19.0);
        app.mouse_down(MouseButton::Left);
        app.mouse_move(110.0, 19.0);
        assert!((get(&app, "valueHigh") - 0.9).abs() < 1e-4);
        app.mouse_up(MouseButton::Left);
    }

    /// Option pressed or released over a transmod control switches its
    /// cursor without a pointer move; a drag keeps its press's cursor.
    #[test]
    fn option_alone_switches_the_transmod_cursor() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let mut knob = Ctrl { class: "CtrlTransmodKnob".into(), name: "K".into(), rect: crate::ctrl::Rect::new(10, 10, 32, 32), visible: true, enabled: true, ..Ctrl::default() };
        knob.set_attr("editingDepth", "true".into());
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 100, 100), visible: true, enabled: true, children: vec![knob], ..Ctrl::default() };
        let mut app = App::new(skin, root);
        app.mouse_move(26.0, 26.0);
        assert_eq!(app.cursor, crate::cursor::Cursor::image("TransmodBoth"));
        app.mods.alt = true;
        app.modifiers_changed();
        assert_eq!(app.cursor, crate::cursor::Cursor::image("TransmodPrimary"));
        app.mods.alt = false;
        app.modifiers_changed();
        assert_eq!(app.cursor, crate::cursor::Cursor::image("TransmodBoth"));
        app.mouse_down(MouseButton::Left);
        app.mods.alt = true;
        app.modifiers_changed();
        assert_eq!(app.cursor, crate::cursor::Cursor::image("TransmodBoth"), "the drag keeps its cursor");
        app.mouse_up(MouseButton::Left);
    }

    /// Controls that draw the same twice are kept as pixels: later frames
    /// composite them and come out the same as the first.
    #[test]
    fn kept_drawings_render_the_same_frames() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let mut button = Ctrl { class: "CtrlButton".into(), name: "B".into(), text: "Go".into(), rect: crate::ctrl::Rect::new(10, 10, 60, 24), visible: true, enabled: true, ..Ctrl::default() };
        button.set_attr("fillColour", "#4060a0".into());
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 120, 60), visible: true, enabled: true, children: vec![button], ..Ctrl::default() };
        let mut app = App::new(skin, root);
        let first = app.render(1.0).clone();
        assert!(app.skin.cache.is_empty(), "kept only once seen twice");
        let second = app.render(1.0).clone();
        assert!(!app.skin.cache.is_empty());
        let third = app.render(1.0).clone();
        assert_eq!(first.data(), second.data());
        assert_eq!(first.data(), third.data());
        // A change draws anew.
        app.root.children[0].on = true;
        let on = app.render(1.0).clone();
        assert_ne!(on.data(), first.data());
    }

    /// A menu's hover repaints the menu over the kept pixels beneath it:
    /// the same frame as a full render, also after other repaints under
    /// and beside the menu.
    #[test]
    fn menu_hover_frames_match_full_renders() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let panel = |name: &str, r: crate::ctrl::Rect, col: &str| {
            let mut c = Ctrl { class: "CtrlPanel".into(), name: name.into(), rect: r, visible: true, enabled: true, ..Ctrl::default() };
            c.set_attr("fillColour", col.into());
            c
        };
        let button = Ctrl { class: "CtrlPanel".into(), name: "Opener".into(), rect: crate::ctrl::Rect::new(20, 10, 40, 16), visible: true, enabled: true, ..Ctrl::default() };
        let kids = vec![panel("Under", crate::ctrl::Rect::new(10, 30, 120, 90), "#336699"), panel("Beside", crate::ctrl::Rect::new(160, 30, 30, 30), "#996633"), button];
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 200, 160), visible: true, enabled: true, children: kids, ..Ctrl::default() };
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let mut app = App::new(skin.clone(), root.clone());
            let _ = app.render_frame_with(scale, None);
            app.open_menu(&[2], vec!["One".into(), "Two".into(), String::new(), "Three".into()], None);
            let m = app.menu.clone().unwrap();
            let check = |app: &mut App, what: &str| {
                let partial = app.render_frame_with(scale, None).clone();
                let full = crate::render_full(&app.skin, &mut app.fonts, &app.root, scale, None, app.menu.as_ref(), None, None);
                assert!(partial.data() == full.data(), "scale {scale}: {what}");
            };
            check(&mut app, "opened");
            for (k, i) in [0, 1, 3, 0, 1].into_iter().enumerate() {
                let _ = app.mouse_move(m.x + 5.0, m.y + 10.0 + i as f32 * 20.0);
                assert!(!app.dirty && app.needs_redraw());
                check(&mut app, &format!("hover {k}"));
                // Something beneath the menu and something beside it change.
                let (path, col) = if k % 2 == 0 { (0, "#00ff00") } else { (1, "#ff00ff") };
                app.ctrl_mut(&[path]).unwrap().set_attr("fillColour", col.into());
                let r = app.abs_rect(&[path]);
                app.invalidate_rect(r);
                check(&mut app, &format!("repaint {k}"));
            }
            // Off the items: no highlight.
            let _ = app.mouse_move(m.x - 5.0, m.y - 5.0);
            check(&mut app, "left");
        }
    }

    /// A dialog sliding over a shaded window repaints only where it was and
    /// goes, over the kept pixels beneath it: the same frame as a full
    /// render at every step, also when something beneath it changes.
    #[test]
    fn slide_frames_match_full_renders() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let panel = |name: &str, r: crate::ctrl::Rect, col: &str| {
            let mut c = Ctrl { class: "CtrlPanel".into(), name: name.into(), rect: r, visible: true, enabled: true, ..Ctrl::default() };
            c.set_attr("fillColour", col.into());
            c
        };
        let mut dialog = panel("Dialog", crate::ctrl::Rect::new(50, 20, 100, 80), "#c0c0c0");
        dialog.children.push(panel("Field", crate::ctrl::Rect::new(10, 10, 60, 20), "#204080"));
        let mut shade = panel("Shade", crate::ctrl::Rect::new(0, 0, 200, 160), "#20202080");
        shade.zorder = 1001;
        shade.children.push(dialog);
        let kids = vec![panel("Under", crate::ctrl::Rect::new(10, 30, 120, 90), "#336699"), panel("Beside", crate::ctrl::Rect::new(160, 30, 30, 30), "#996633"), shade];
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 200, 160), visible: true, enabled: true, children: kids, ..Ctrl::default() };
        for scale in [1.0f32, 1.5, 2.0] {
            let mut app = App::new(skin.clone(), root.clone());
            let _ = app.render_frame_with(scale, None);
            let path = [2, 0];
            app.animate_rect(&path, crate::ctrl::Rect::new(50, -80, 100, 80), crate::ctrl::Rect::new(50, 20, 100, 80), 60.0, crate::collapse::exponential, 7);
            let check = |app: &mut App, what: &str| {
                let partial = app.render_frame_with(scale, None).clone();
                let full = crate::render_full(&app.skin, &mut app.fonts, &app.root, scale, None, None, None, None);
                assert!(partial.data() == full.data(), "scale {scale}: {what}");
            };
            check(&mut app, "started");
            let mut over = 0;
            for k in 0.. {
                std::thread::sleep(std::time::Duration::from_millis(8));
                let ended = app.animate().iter().any(|e| matches!(e, UiEvent::Animated { tag: 7, .. }));
                assert!(!app.dirty && app.needs_redraw(), "scale {scale}: step {k} repaints a part");
                if k == 2 {
                    // Something beneath the shade changes mid-slide.
                    app.ctrl_mut(&[0]).unwrap().set_attr("fillColour", "#00ff00".into());
                    let r = app.abs_rect(&[0]);
                    app.invalidate_rect(r);
                }
                check(&mut app, &format!("step {k}"));
                if app.slide_under.is_some() {
                    over += 1;
                    let (w, h) = app.size();
                    let area: i32 = app.frame_damage.as_ref().unwrap().iter().map(|r| r.w * r.h).sum();
                    assert!(area < w * h, "scale {scale}: step {k} repaints less than the window");
                }
                if ended {
                    break;
                }
            }
            assert!(over > 0, "scale {scale}: steps drew over the kept pixels");
        }
    }

    /// Presses, releases and menus opening and closing repaint only what
    /// they change: no whole-window repaint, the same frame as a full
    /// render.
    #[test]
    fn clicks_repaint_only_what_they_change() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let mut back = Ctrl { class: "CtrlPanel".into(), name: "Back".into(), rect: crate::ctrl::Rect::new(0, 30, 200, 130), visible: true, enabled: true, ..Ctrl::default() };
        back.set_attr("fillColour", "#335577".into());
        let button = |name: &str, x: i32, momentary: bool| {
            let mut b = Ctrl { class: "CtrlButton".into(), name: name.into(), rect: crate::ctrl::Rect::new(x, 6, 40, 18), visible: true, enabled: true, ..Ctrl::default() };
            b.set_attr("optIsMomentary", momentary.to_string());
            b
        };
        let root = Ctrl {
            class: "root".into(),
            rect: crate::ctrl::Rect::new(0, 0, 200, 160),
            visible: true,
            enabled: true,
            children: vec![back, button("Toggle", 10, false), button("Opener", 60, true)],
            ..Ctrl::default()
        };
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let mut app = App::new(skin.clone(), root.clone());
            let _ = app.render_frame_with(scale, None);
            let check = |app: &mut App, what: &str| {
                assert!(!app.dirty, "scale {scale}: {what} repaints the whole window");
                let partial = app.render_frame_with(scale, None).clone();
                let full = crate::render_full(&app.skin, &mut app.fonts, &app.root, scale, None, app.menu.as_ref(), None, None);
                let off: Vec<usize> = (0..partial.data().len() / 4).filter(|i| partial.data()[i * 4..i * 4 + 4] != full.data()[i * 4..i * 4 + 4]).collect();
                assert!(
                    off.is_empty(),
                    "scale {scale}: {what}: {} differ, first {:?}",
                    off.len(),
                    off.iter().take(5).map(|i| (i % partial.width() as usize, i / partial.width() as usize, &partial.data()[i * 4..i * 4 + 4], &full.data()[i * 4..i * 4 + 4])).collect::<Vec<_>>()
                );
            };
            let click = |app: &mut App, x: f32, y: f32, what: &str| {
                let _ = app.mouse_move(x, y);
                let mut ev = app.mouse_down(MouseButton::Left);
                check(app, &format!("{what} press"));
                ev.extend(app.mouse_up(MouseButton::Left));
                check(app, &format!("{what} release"));
                ev
            };
            for k in 0..2 {
                let ev = click(&mut app, 30.0, 15.0, "toggle");
                assert!(ev.iter().any(|e| matches!(e, UiEvent::Clicked { name, on, .. } if name == "Toggle" && *on == (k == 0))));
            }
            // Opened from the click, closed by a click beside it, then
            // opened again and an item chosen.
            for close_at in [(190.0, 150.0), (0.0, 0.0)] {
                let ev = click(&mut app, 80.0, 15.0, "opener");
                assert!(ev.iter().any(|e| matches!(e, UiEvent::Clicked { name, .. } if name == "Opener")));
                app.open_menu(&[2], vec!["One".into(), "Two".into()], None);
                check(&mut app, "menu opened");
                let m = app.menu.clone().unwrap();
                let at = if close_at.0 > 0.0 { close_at } else { (m.x + 5.0, m.y + 30.0) };
                let _ = app.mouse_move(at.0, at.1);
                check(&mut app, "menu hovered");
                let ev = app.mouse_down(MouseButton::Left);
                assert!(app.menu.is_none());
                check(&mut app, "menu closed");
                assert_eq!(close_at.0 == 0.0, ev.iter().any(|e| matches!(e, UiEvent::MenuSelected { index: 1, .. })));
                let _ = app.mouse_up(MouseButton::Left);
                check(&mut app, "release after the menu");
            }
        }
    }

    /// After a change, a code-drawn control repaints only when its drawer
    /// now draws it differently; the frame stays a full render's.
    #[test]
    fn custom_controls_repaint_when_their_drawing_changes() {
        struct Bars<'a>(&'a std::cell::Cell<[u8; 2]>);
        impl crate::render::CustomDraw for Bars<'_> {
            fn draw(&self, _r: &crate::render::Renderer, p: &mut crate::paint::Painter, c: &Ctrl) -> bool {
                let k = if c.overload == "BarA" {
                    0
                } else if c.overload == "BarB" {
                    1
                } else {
                    return false;
                };
                let v = self.0.get()[k];
                p.fill_rect(crate::paint::RectF::new(0.0, 0.0, c.rect.w as f32, c.rect.h as f32), crate::Colour::rgba(20, 20, 20, 255));
                p.fill_rect(crate::paint::RectF::new(2.0, 2.0, v as f32, 6.0), crate::Colour::rgba(200, 120, 40, 255));
                true
            }
        }
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let bar = |o: &str, y: i32| Ctrl { class: "CtrlPanel".into(), overload: o.into(), rect: crate::ctrl::Rect::new(10, y, 100, 10), visible: true, enabled: true, ..Ctrl::default() };
        let mut label = Ctrl { class: "CtrlPanel".into(), name: "Plain".into(), rect: crate::ctrl::Rect::new(10, 60, 40, 10), visible: true, enabled: true, ..Ctrl::default() };
        label.set_attr("fillColour", "#204060".into());
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 120, 80), visible: true, enabled: true, children: vec![bar("BarA", 10), bar("BarB", 30), label], ..Ctrl::default() };
        let state = std::cell::Cell::new([30u8, 50]);
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let mut app = App::new(skin.clone(), root.clone());
            let d = Bars(&state);
            let _ = app.render_frame_with(scale, Some(&d));
            let step = |app: &mut App, s: [u8; 2], colour: &str, want: &[crate::ctrl::Rect]| {
                let before = app.marks();
                state.set(s);
                app.ctrl_mut(&[2]).unwrap().set_attr("fillColour", colour.into());
                app.invalidate_changes_with(&before, Some(&d));
                let mut got = app.pending_damage().to_vec();
                got.sort_by_key(|r| (r.y, r.x));
                assert_eq!(got, want, "scale {scale}: {s:?}");
                let partial = app.render_frame_with(scale, Some(&d)).clone();
                let full = crate::render_full(&app.skin, &mut app.fonts, &app.root, scale, Some(&d), None, None, None);
                assert!(partial.data() == full.data(), "scale {scale}: {s:?}");
            };
            let (a, b, plain) = (crate::ctrl::Rect::new(10, 10, 100, 10), crate::ctrl::Rect::new(10, 30, 100, 10), crate::ctrl::Rect::new(10, 60, 40, 10));
            // Nothing changed: nothing repaints.
            step(&mut app, [30, 50], "#204060", &[]);
            // One bar's state: that bar.
            step(&mut app, [30, 70], "#204060", &[b]);
            // The other bar and a plain control (with a pixel round it for
            // an outline).
            let plain = crate::ctrl::Rect::new(plain.x - 1, plain.y - 1, plain.w + 2, plain.h + 2);
            step(&mut app, [10, 70], "#406080", &[a, plain, plain]);
            // Back to an earlier state: still repainted.
            step(&mut app, [30, 50], "#406080", &[a, b]);
            state.set([30, 50]);
        }
    }

    /// A code-drawn control marked `optRepaintWhole` whose drawing changed
    /// without an invalidation (the drawer's state moved on its own)
    /// repaints whole when other damage touches part of it: never part new,
    /// part old, with the frame then counted as showing the new drawing.
    #[test]
    fn partly_damaged_custom_controls_repaint_whole() {
        struct List<'a>(&'a std::cell::Cell<u8>);
        impl crate::render::CustomDraw for List<'_> {
            fn draw(&self, _r: &crate::render::Renderer, p: &mut crate::paint::Painter, c: &Ctrl) -> bool {
                if c.overload != "List" {
                    return false;
                }
                // The selected row's band.
                p.fill_rect(crate::paint::RectF::new(0.0, 0.0, c.rect.w as f32, c.rect.h as f32), crate::Colour::rgba(240, 240, 240, 255));
                p.fill_rect(crate::paint::RectF::new(0.0, self.0.get() as f32 * 10.0, c.rect.w as f32, 10.0), crate::Colour::rgba(120, 180, 240, 255));
                true
            }
        }
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let row = std::cell::Cell::new(1u8);
        let mut list = Ctrl { class: "CtrlPanel".into(), overload: "List".into(), rect: crate::ctrl::Rect::new(10, 10, 100, 60), visible: true, enabled: true, ..Ctrl::default() };
        // Without the option (a panel repainting its own parts), a corner
        // repaint stays a corner.
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 120, 80), visible: true, enabled: true, children: vec![list.clone()], ..Ctrl::default() };
        {
            let mut app = App::new(skin.clone(), root);
            let d = List(&row);
            row.set(1);
            let _ = app.render_frame_with(1.0, Some(&d));
            row.set(3);
            app.invalidate_rect(crate::ctrl::Rect::new(0, 0, 30, 30));
            let _ = app.render_frame_with(1.0, Some(&d));
            assert_eq!(app.frame_damage.as_ref().map(|d| d.len()), Some(1));
            assert!(app.frame_damage.as_ref().unwrap()[0].w < 100);
        }
        list.set_attr("optRepaintWhole", "true".into());
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 120, 80), visible: true, enabled: true, children: vec![list], ..Ctrl::default() };
        for scale in [1.0f32, 1.5, 2.0] {
            let mut app = App::new(skin.clone(), root.clone());
            let d = List(&row);
            row.set(1);
            let _ = app.render_frame_with(scale, Some(&d));
            // The selection moves with no invalidation; something else
            // repaints a corner of the list.
            row.set(3);
            app.invalidate_rect(crate::ctrl::Rect::new(0, 0, 30, 30));
            let partial = app.render_frame_with(scale, Some(&d)).clone();
            let full = crate::render_full(&app.skin, &mut app.fonts, &app.root, scale, Some(&d), None, None, None);
            assert!(partial.data() == full.data(), "scale {scale}: the list repainted in part");
            // Unchanged, a corner repaint stays a corner.
            app.invalidate_rect(crate::ctrl::Rect::new(0, 0, 30, 30));
            let _ = app.render_frame_with(scale, Some(&d));
            assert_eq!(app.frame_damage.as_ref().map(|d| d.len()), Some(1), "scale {scale}");
            assert!(app.frame_damage.as_ref().unwrap()[0].w < 100, "scale {scale}");
        }
    }

    #[test]
    fn custom_controls_get_the_sideways_wheel() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let list = Ctrl { class: "CtrlPanel".into(), overload: "List".into(), rect: crate::ctrl::Rect::new(10, 10, 100, 60), visible: true, enabled: true, ..Ctrl::default() };
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 120, 80), visible: true, enabled: true, children: vec![list], ..Ctrl::default() };
        let mut app = App::new(skin, root);
        app.mouse_move(50.0, 30.0);
        let wheel = |ev: Vec<UiEvent>| match ev.as_slice() {
            [UiEvent::Wheel { overload, dy, dx, .. }] if overload == "List" => (*dy, *dx),
            other => panic!("{other:?}"),
        };
        // A plain wheel has no sideways part.
        assert_eq!(wheel(app.mouse_scroll(0.0, 2.0, true)), (2.0, 0.0));
        // A sideways swipe keeps its dominant axis in dy and sets dx.
        assert_eq!(wheel(app.mouse_scroll(-36.0, 9.0, false)), (-2.0, -2.0));
        // Shift turns the wheel sideways.
        app.mods.shift = true;
        assert_eq!(wheel(app.mouse_scroll(0.0, -1.0, true)), (-1.0, -1.0));
        assert_eq!(wheel(app.mouse_wheel(1.0)), (1.0, 1.0));
    }

    #[test]
    fn dragable_value_boxes_drag_their_value() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let mut vb = Ctrl { class: "CtrlValueBox".into(), name: "Num".into(), rect: crate::ctrl::Rect::new(10, 50, 30, 17), visible: true, enabled: true, ..Ctrl::default() };
        vb.set_attr("optSingleClickEdit", "false".into());
        let mut plain = vb.clone();
        plain.name = "Plain".into();
        plain.rect = crate::ctrl::Rect::new(60, 50, 30, 17);
        vb.set_attr("dragable", "true".into());
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 200, 300), visible: true, enabled: true, children: vec![vb, plain], ..Ctrl::default() };
        let mut app = App::new(skin, root);
        app.mouse_move(20.0, 58.0);
        app.mouse_down(MouseButton::Left);
        let ev = app.mouse_move(20.0, 8.0);
        assert!(ev.iter().any(|e| matches!(e, UiEvent::ValueChanged { name, value, .. } if name == "Num" && (*value - 0.25).abs() < 1e-4)));
        app.mouse_up(MouseButton::Left);
        // Without `dragable` the press passes through: no value change.
        app.mouse_move(70.0, 58.0);
        app.mouse_down(MouseButton::Left);
        let ev = app.mouse_move(70.0, 8.0);
        assert!(!ev.iter().any(|e| matches!(e, UiEvent::ValueChanged { .. })));
        app.mouse_up(MouseButton::Left);
    }

    /// A press in a key list gives it the keys until a press elsewhere.
    #[test]
    fn a_pressed_list_has_the_keys() {
        struct T(App, Vec<UiEvent>);
        impl crate::keys::Target for T {
            fn app(&mut self) -> &mut App {
                &mut self.0
            }
            fn event(&mut self, ev: &UiEvent) {
                self.1.push(ev.clone());
            }
        }
        let mut list = v2_ctrl("CtrlPanel", "Files", crate::ctrl::Rect::new(0, 0, 100, 100), 0.0);
        list.overload = "FileList".into();
        let mut app = v2_app(vec![list, v2_ctrl("CtrlPanel", "Else", crate::ctrl::Rect::new(100, 0, 100, 100), 0.0)]);
        app.key_lists = &["FileList"];
        let mut t = T(app, Vec::new());
        let back = |t: &mut T| {
            t.1.clear();
            crate::keys::key_down(t, &crate::keys::Key::Named("Backspace"), false);
            t.1.iter().find_map(|e| if let UiEvent::Shortcut { key, .. } = e { Some(key.clone()) } else { None })
        };
        assert_eq!(back(&mut t).as_deref(), Some("delete"));
        for (x, on) in [(50.0, true), (150.0, false), (50.0, true)] {
            t.0.mouse_move(x, 50.0);
            t.0.mouse_down(MouseButton::Left);
            t.0.mouse_up(MouseButton::Left);
            assert_eq!(t.0.list_keys(), on);
            assert_eq!(back(&mut t).as_deref(), Some(if on { "backspace" } else { "delete" }));
        }
    }

    fn v2_app(children: Vec<Ctrl>) -> App {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 400, 400), visible: true, enabled: true, children, ..Ctrl::default() };
        let mut app = App::new(skin, root);
        app.v2_controls = true;
        app
    }

    fn v2_ctrl(class: &str, name: &str, rect: crate::ctrl::Rect, value: f32) -> Ctrl {
        Ctrl { class: class.into(), name: name.into(), rect, visible: true, enabled: true, value, ..Ctrl::default() }
    }

    fn last_value(ev: &[UiEvent]) -> Option<f32> {
        ev.iter().rev().find_map(|e| if let UiEvent::ValueChanged { value, .. } = e { Some(*value) } else { None })
    }

    #[test]
    fn v2_knobs_drag_relatively_with_shift_for_fine() {
        let mut app = v2_app(vec![v2_ctrl("CtrlKnob", "K", crate::ctrl::Rect::new(10, 200, 30, 30), 0.9)]);
        app.mouse_move(25.0, 215.0);
        app.mouse_down(MouseButton::Left);
        // 40 px up: clamped at 1 ...
        assert_eq!(last_value(&app.mouse_move(25.0, 175.0)), Some(1.0));
        // ... and 20 px back down responds at once.
        let v = last_value(&app.mouse_move(25.0, 195.0)).unwrap();
        assert!((v - 0.9).abs() < 1e-5, "{v}");
        // Shift alone: 2000 px a turn.
        app.mods.shift = true;
        let v = last_value(&app.mouse_move(25.0, 215.0)).unwrap();
        assert!((v - 0.89).abs() < 1e-5, "{v}");
        app.mouse_up(MouseButton::Left);
    }

    #[test]
    fn v2_transmod_depth_drags_snap_and_reanchor() {
        let mut k = v2_ctrl("CtrlTransmodKnob", "T", crate::ctrl::Rect::new(10, 200, 40, 40), 0.5);
        k.set_attr("editingDepth", "true".into());
        k.set_attr("baseValue", "0.5".into());
        let mut app = v2_app(vec![k]);
        // The ring (outside the centre circle) edits the depth.
        app.mouse_move(12.0, 202.0);
        app.mouse_down(MouseButton::Left);
        // 10 px up = 0.05 of the end: still on the base.
        assert_eq!(last_value(&app.mouse_move(12.0, 192.0)), None);
        // 40 px up = 0.2: 0.1 behind → depth 0.1 → value 0.55.
        let v = last_value(&app.mouse_move(12.0, 162.0)).unwrap();
        assert!((v - 0.55).abs() < 1e-5, "{v}");
        // Shift re-anchors here: 200 px more = 0.1 of depth, no snapping.
        app.mods.shift = true;
        assert_eq!(last_value(&app.mouse_move(12.0, 162.0)), None);
        let v = last_value(&app.mouse_move(12.0, -38.0)).unwrap();
        assert!((v - 0.6).abs() < 1e-5, "{v}");
        app.mouse_up(MouseButton::Left);
        app.mods.shift = false;
        // Wheel over the ring: the end moves 1/150 a step.
        app.mouse_move(12.0, 202.0);
        let v = last_value(&app.mouse_scroll(0.0, 3.0, true)).unwrap();
        assert!((v - (0.6 + 0.5 / 150.0)).abs() < 1e-5, "{v}");
        // Over the centre: the base moves (marked as a base edit until the
        // next input).
        app.mouse_move(30.0, 220.0);
        let ev = app.mouse_scroll(0.0, -1.0, true);
        assert!((last_value(&ev).unwrap() - (0.5 - 1.0 / 150.0)).abs() < 1e-5);
        assert_eq!(app.ctrl(&[0]).unwrap().attr("dragPart"), Some("primary"));
        app.mouse_move(30.0, 221.0);
        assert_eq!(app.ctrl(&[0]).unwrap().attr("dragPart"), None);
    }

    /// A transmod slider's depth drag sticks at the base like a knob's, so
    /// dragging the end back to the base clears the modulation.
    #[test]
    fn v2_transmod_slider_depth_snaps_to_the_base() {
        let mut s = v2_ctrl("CtrlTransmodSlider", "S", crate::ctrl::Rect::new(10, 10, 16, 132), 0.65);
        s.set_attr("editingDepth", "true".into());
        s.set_attr("baseValue", "0.5".into());
        let mut app = v2_app(vec![s]);
        // The strip (right 4 px) edits the depth: end 0.8, 120 px of travel.
        app.mouse_move(24.0, 60.0);
        app.mouse_down(MouseButton::Left);
        // 0.3 down: the end reaches the base, the depth is 0.
        assert_eq!(last_value(&app.mouse_move(24.0, 96.0)), Some(0.5));
        // 0.1 further it still sticks.
        assert_eq!(last_value(&app.mouse_move(24.0, 108.0)), None);
        assert_eq!(app.ctrl(&[0]).unwrap().value, 0.5);
        // Past the zone it lags the pointer by 0.1: end 0.4, depth −0.1.
        let v = last_value(&app.mouse_move(24.0, 120.0)).unwrap();
        assert!((v - 0.45).abs() < 1e-5, "{v}");
        app.mouse_up(MouseButton::Left);
    }

    #[test]
    fn v2_plain_knobs_and_sliders_pass_the_wheel_on() {
        let mut app = v2_app(vec![v2_ctrl("CtrlKnob", "K", crate::ctrl::Rect::new(10, 10, 30, 30), 0.5), v2_ctrl("CtrlSlider", "S", crate::ctrl::Rect::new(60, 10, 20, 100), 0.5)]);
        app.mouse_move(20.0, 20.0);
        assert!(app.mouse_scroll(0.0, 1.0, true).is_empty());
        app.mouse_move(70.0, 50.0);
        assert!(app.mouse_scroll(0.0, 1.0, true).is_empty());
        assert_eq!(app.ctrl(&[0]).unwrap().value, 0.5);
    }

    #[test]
    fn v2_sliders_jump_to_the_press_and_fine_drag() {
        let mut app = v2_app(vec![v2_ctrl("CtrlSlider", "S", crate::ctrl::Rect::new(10, 10, 20, 120), 0.0)]);
        // Thumb at the bottom (100..120); a press at local y 50 jumps.
        app.mouse_move(20.0, 60.0);
        let v = last_value(&app.mouse_down(MouseButton::Left)).unwrap();
        assert!((v - (1.0 - 50.0 / 120.0)).abs() < 1e-5, "{v}");
        // 10 px over a 100 px track ...
        let v2 = last_value(&app.mouse_move(20.0, 50.0)).unwrap();
        assert!((v2 - v - 0.1).abs() < 1e-5);
        // ... and 20 times slower with shift alone.
        app.mods.shift = true;
        app.mouse_move(20.0, 50.0);
        let v3 = last_value(&app.mouse_move(20.0, 30.0)).unwrap();
        assert!((v3 - v2 - 0.01).abs() < 1e-5, "{v3} {v2}");
        app.mouse_up(MouseButton::Left);
        // A press on the thumb does not jump.
        app.mods.shift = false;
        assert!(last_value(&app.mouse_down(MouseButton::Left)).is_none());
        app.mouse_up(MouseButton::Left);
    }

    /// Dreist #268: a `springTo` knob follows the drag, then goes back.
    #[test]
    fn spring_knobs_go_back_when_let_go() {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let mut knob = Ctrl { class: "CtrlKnob".into(), name: "K".into(), rect: crate::ctrl::Rect::new(10, 10, 20, 20), visible: true, enabled: true, value: 0.5, ..Ctrl::default() };
        knob.set_attr("springTo", "0.5".into());
        let root = Ctrl { class: "root".into(), rect: crate::ctrl::Rect::new(0, 0, 100, 100), visible: true, enabled: true, children: vec![knob], ..Ctrl::default() };
        let mut app = App::new(skin, root);
        app.mouse_move(20.0, 20.0);
        app.mouse_down(MouseButton::Left);
        app.mouse_move(20.0, 0.0);
        assert!((app.root.children[0].value - 0.6).abs() < 1e-4);
        app.mouse_up(MouseButton::Left);
        assert_eq!(app.root.children[0].value, 0.5);
    }

    #[test]
    fn v2_double_clicks_on_knobs_start_no_drag() {
        let mut app = v2_app(vec![v2_ctrl("CtrlKnob", "K", crate::ctrl::Rect::new(10, 10, 30, 30), 0.5)]);
        app.mouse_move(20.0, 20.0);
        app.mouse_down(MouseButton::Left);
        app.mouse_up(MouseButton::Left);
        let ev = app.mouse_down(MouseButton::Left);
        assert!(matches!(ev.as_slice(), [UiEvent::DoubleClicked { .. }]), "{ev:?}");
        assert!(last_value(&app.mouse_move(20.0, 0.0)).is_none());
        app.mouse_up(MouseButton::Left);
    }

    #[test]
    fn v2_value_boxes_drag_and_wheel_in_units() {
        let mut vb = v2_ctrl("CtrlValueBox", "Num", crate::ctrl::Rect::new(10, 50, 30, 17), 4.0);
        for (k, v) in [("optSingleClickEdit", "false"), ("realMinValue", "1"), ("realMaxValue", "16"), ("realIncDecRange", "1")] {
            vb.set_attr(k, v.into());
        }
        let mut off = vb.clone();
        off.name = "Off".into();
        off.rect = crate::ctrl::Rect::new(60, 50, 30, 17);
        off.set_attr("optCanBeDragged", "false".into());
        let mut app = v2_app(vec![vb, off]);
        app.mouse_move(20.0, 58.0);
        app.mouse_down(MouseButton::Left);
        // 40 px up: 15 · 40 / 200 = 3 units.
        let v = last_value(&app.mouse_move(20.0, 18.0)).unwrap();
        assert!((v - 7.0).abs() < 1e-4, "{v}");
        app.mouse_up(MouseButton::Left);
        app.mouse_move(20.0, 58.0);
        assert_eq!(last_value(&app.mouse_scroll(0.0, -1.0, true)), Some(6.0));
        app.mouse_move(70.0, 58.0);
        app.mouse_down(MouseButton::Left);
        assert!(last_value(&app.mouse_move(70.0, 18.0)).is_none());
        app.mouse_up(MouseButton::Left);
    }

    #[test]
    fn tempo_boxes_drag_the_whole_part_or_the_fraction() {
        let mut tb = v2_ctrl("CtrlTempoBox", "BPM", crate::ctrl::Rect::new(10, 10, 40, 15), 0.0);
        tb.text = "120.50".into();
        let mut app = v2_app(vec![tb]);
        // Left half: the whole part, 1.15 BPM a pixel (floored).
        app.mouse_move(15.0, 15.0);
        app.mouse_down(MouseButton::Left);
        let v = last_value(&app.mouse_move(15.0, 14.0)).unwrap();
        assert!((v - 121.5).abs() < 1e-3, "{v}");
        app.mouse_up(MouseButton::Left);
        assert_eq!(app.ctrl(&[0]).unwrap().text, "121.50");
        assert!(!app.is_editing());
        // Right half: the fraction (kept by the box, from 0).
        app.mouse_move(45.0, 15.0);
        std::thread::sleep(DOUBLE_CLICK);
        app.mouse_down(MouseButton::Left);
        let v = last_value(&app.mouse_move(45.0, -85.0)).unwrap();
        assert!((v - 121.495).abs() < 1e-3, "{v}");
        app.mouse_up(MouseButton::Left);
        // A double click edits.
        app.mouse_move(45.0, 15.0);
        std::thread::sleep(DOUBLE_CLICK);
        app.mouse_down(MouseButton::Left);
        app.mouse_up(MouseButton::Left);
        app.mouse_down(MouseButton::Left);
        assert!(app.is_editing());
    }

    #[test]
    fn v2_popup_buttons_open_on_the_press() {
        let mut app = v2_app(vec![v2_ctrl("CtrlPopupButton", "P", crate::ctrl::Rect::new(10, 10, 60, 20), 0.0)]);
        app.mouse_move(20.0, 20.0);
        assert!(app.mouse_down(MouseButton::Left).iter().any(|e| matches!(e, UiEvent::Clicked { name, .. } if name == "P")));
        assert!(!app.mouse_up(MouseButton::Left).iter().any(|e| matches!(e, UiEvent::Clicked { .. })));
    }

    /// A popup button's menu marks its current item with a check, so it
    /// gets the icon column: its text must still fit (issue: "Engine group
    /// 1" in the choke menu lost its number).
    #[test]
    fn checked_menus_make_room_for_the_check() {
        let mut app = v2_app(vec![v2_ctrl("CtrlPopupButton", "P", crate::ctrl::Rect::new(10, 10, 20, 20), 0.0)]);
        let items = || vec!["Not cut".to_string(), "Engine group 1".into(), "Global group 8".into()];
        app.open_menu(&[0], items(), None);
        let plain = app.menu.as_ref().unwrap().w;
        app.open_menu(&[0], items(), Some(1));
        assert_eq!(app.menu.as_ref().unwrap().w, plain + 20.0);
    }

    /// A menu opened at the pointer inside a large area (a pattern grid's
    /// step menu) is as wide as its items, not as the area.
    #[test]
    fn menus_at_the_pointer_fit_their_items() {
        let mut app = v2_app(vec![v2_ctrl("CtrlPanel", "Grid", crate::ctrl::Rect::new(10, 10, 600, 200), 0.0), v2_ctrl("CtrlButton", "B", crate::ctrl::Rect::new(10, 220, 150, 20), 0.0)]);
        let items = || vec!["Pen Tool".to_string(), "Erase Tool".into()];
        // A button's menu hangs under it, at least as wide.
        app.mouse_move(20.0, 230.0);
        app.open_menu(&[1], items(), None);
        let m = app.menu.as_ref().unwrap();
        assert_eq!((m.x, m.y, m.w), (10.0, 240.0, 150.0));
        app.mouse_move(200.0, 50.0);
        app.open_menu(&[0], items(), None);
        let m = app.menu.as_ref().unwrap();
        assert!(m.w < 100.0, "a large anchor: at the pointer, {}", m.w);
        assert_eq!((m.x, m.y), (200.0, 50.0));
        app.open_menu_at_pointer(&[0], items(), None);
        let m = app.menu.as_ref().unwrap();
        assert!(m.w < 100.0, "{}", m.w);
        assert_eq!((m.x, m.y), (200.0, 50.0));
        // Near the right and bottom edges it moves inside the window.
        app.mouse_move(395.0, 395.0);
        app.open_menu(&[0], items(), None);
        let m = app.menu.as_ref().unwrap();
        assert!(m.x + m.w <= 400.0 && m.y + m.height() <= 400.0, "{} {} {}", m.x, m.y, m.w);
        assert_eq!((m.x, m.y), menu_origin((395.0, 395.0), (m.w, m.height()), (400.0, 400.0)));
    }

    /// [re:4c1d6e]: a sub menu item opens its sub menu beside it as soon as
    /// the pointer is over it; moving over another item of the parent
    /// closes it, over the opener keeps it; picks report their level.
    #[test]
    fn sub_menus_cascade_beside_their_item() {
        let picked = |ev: &[UiEvent]| ev.iter().find_map(|e| if let UiEvent::MenuSelected { index, .. } = e { Some(*index) } else { None });
        let mut app = v2_app(vec![v2_ctrl("CtrlPanel", "Grid", crate::ctrl::Rect::new(0, 0, 400, 400), 0.0)]);
        let row = |m: &crate::menu::Menu, i: usize| (m.x + 10.0, m.y + 20.0 * i as f32 + 10.0);
        let top = || vec!["Cut".to_string(), String::new(), "Insert ▸".into(), "Colour ▸".into(), "Clear".into()];
        let sub = || vec!["A".to_string(), "B".into(), "C".into()];
        app.mouse_move(50.0, 50.0);
        app.open_menu(&[0], top(), None);
        let root = app.menu.clone().unwrap();
        assert_eq!((root.level(), app.menu_opening_level()), (0, 0));
        // Over "Insert ▸": its pick is reported at once, the menus stay
        // open and the next menu opens beside the item.
        let (x, y) = row(&root, 2);
        assert_eq!(picked(&app.mouse_move(x, y)), Some(2));
        assert_eq!((app.menu_picked_level(), app.menu_opening_level()), (0, 1));
        app.open_menu(&[0], sub(), None);
        let m = app.menu.clone().unwrap();
        assert_eq!(m.level(), 1);
        assert_eq!((m.x, m.y), (root.x + root.w - 2.0, root.y + 40.0 - 4.0));
        assert_eq!(m.parents[0].hover, Some(2), "the opener stays lit");
        // Over the opener and the divider: the sub menu stays.
        assert!(app.mouse_move(x + 5.0, y).is_empty());
        let (dx, dy) = row(&root, 1);
        assert!(app.mouse_move(dx, dy).is_empty());
        assert_eq!(app.menu.as_ref().unwrap().level(), 1);
        // A pick in the sub menu reports level 1 and closes all.
        let (sx, sy) = row(&m, 1);
        app.mouse_move(sx, sy);
        app.mouse_down(MouseButton::Left);
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), Some(1));
        assert_eq!(app.menu_picked_level(), 1);
        assert!(app.menu.is_none());
        // Back in the parent: another sub menu item replaces the sub menu,
        // a plain item closes it and is picked from level 0.
        app.mouse_move(50.0, 50.0);
        app.open_menu(&[0], top(), None);
        app.mouse_move(x, y);
        app.open_menu(&[0], sub(), None);
        let (cx, cy) = row(&root, 3);
        assert_eq!(picked(&app.mouse_move(cx, cy)), Some(3));
        assert_eq!(app.menu_picked(), (0, 1), "picked in the parent of the open sub menu");
        assert_eq!(app.menu.as_ref().unwrap().level(), 0, "Insert's sub menu closed");
        app.open_menu(&[0], sub(), None);
        assert_eq!(app.menu.as_ref().unwrap().parents[0].hover, Some(3));
        let (px, py) = row(&root, 4);
        assert!(app.mouse_move(px, py).is_empty());
        assert_eq!(app.menu.as_ref().unwrap().level(), 0);
        app.mouse_down(MouseButton::Left);
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), Some(4));
        assert_eq!(app.menu_picked(), (0, 1), "the application's state is the sub menu's");
        // Nothing opened for a sub menu item: the next menu opens anew.
        app.open_menu(&[0], top(), None);
        app.mouse_move(x, y);
        app.mouse_move(px, py);
        assert_eq!(app.menu_opening_level(), 0);
    }

    /// [re:4c1d6e]: an application's per-level menu state. A pick in a
    /// parent gets the parent's state back; a part of the application
    /// whose menu opened as a sub menu of another part's has none there.
    #[test]
    fn cascade_keeps_each_level_state() {
        use crate::menu::Cascade;
        let mut app = v2_app(vec![v2_ctrl("CtrlPanel", "Grid", crate::ctrl::Rect::new(0, 0, 400, 400), 0.0)]);
        let row = |m: &crate::menu::Menu, i: usize| (m.x + 10.0, m.y + 20.0 * i as f32 + 10.0);
        let (mut main, mut sub) = (Cascade::<&str>::default(), Cascade::<&str>::default());
        app.mouse_move(50.0, 50.0);
        app.open_menu(&[0], vec!["Options ▸".into(), "Help ▸".into(), "About".into()], None);
        let root = app.menu.clone().unwrap();
        let (x, y) = row(&root, 0);
        app.mouse_move(x, y);
        assert_eq!(main.pick(&app, Some("main")), Some("main"));
        // Another part opens the sub menu.
        app.open_menu(&[0], vec!["A".into(), "B".into()], None);
        let (x, y) = row(&root, 2);
        app.mouse_move(x, y);
        app.mouse_down(MouseButton::Left);
        app.mouse_up(MouseButton::Left);
        assert_eq!(sub.pick(&app, Some("sub")), None, "the sub menu's part has no state in the main menu");
        assert_eq!(main.pick(&app, None), Some("main"));
    }

    /// [re:4c1d6e]: a sub menu that would leave the window opens on the
    /// parent's left, and so do the sub menus of a menu that did; then it
    /// moves up to fit.
    #[test]
    fn sub_menus_flip_left_at_the_window_edge() {
        let mut app = v2_app(vec![v2_ctrl("CtrlPanel", "Grid", crate::ctrl::Rect::new(0, 0, 400, 400), 0.0)]);
        let open_sub = |app: &mut App, i: usize, items: Vec<String>| {
            let m = app.menu.clone().unwrap();
            app.mouse_move(m.x + 10.0, m.y + 20.0 * i as f32 + 10.0);
            app.open_menu(&[0], items, None);
            (m, app.menu.clone().unwrap())
        };
        let subs = || (0..3).map(|i| format!("Sub {i} ▸")).collect::<Vec<_>>();
        app.mouse_move(330.0, 300.0);
        app.open_menu(&[0], subs(), None);
        let (p, m) = open_sub(&mut app, 2, subs());
        assert_eq!(m.x, p.x + 2.0 - m.w, "no room on the right");
        let (p2, m2) = open_sub(&mut app, 0, (0..10).map(|i| format!("Item {i}")).collect());
        assert_eq!(m2.x, p2.x + 2.0 - m2.w, "follows its parent to the left");
        assert_eq!(m2.y + m2.height(), 400.0, "moved up to fit");
        assert!(p.x > p2.x);
    }

    /// A menu with more items than the window has room for shows what fits
    /// and scrolls: with the wheel, and while the pointer is over the arrow
    /// rows at its ends. Picks and sub menus go by the item shown.
    #[test]
    fn menus_taller_than_the_window_scroll() {
        let mut app = v2_app(vec![v2_ctrl("CtrlPanel", "Grid", crate::ctrl::Rect::new(0, 0, 400, 400), 0.0)]);
        let items = || (0..30).map(|i| if i == 25 { "Sub ▸".to_string() } else { format!("Item {i}") }).collect::<Vec<_>>();
        app.mouse_move(50.0, 100.0);
        app.open_menu(&[0], items(), None);
        let m = app.menu.clone().unwrap();
        assert_eq!((m.y, m.height()), (0.0, 400.0), "the window's height");
        assert_eq!(m.item_at(m.x + 5.0, 10.0), Some(0));
        assert_eq!(m.item_at(m.x + 5.0, 390.0), None, "the arrow row at the bottom");
        // The wheel: down to the end, no further.
        app.mouse_move(m.x + 5.0, 200.0);
        for _ in 0..20 {
            app.mouse_scroll(0.0, -1.0, true);
        }
        let m = app.menu.clone().unwrap();
        assert_eq!(m.item_at(m.x + 5.0, 10.0), None, "the arrow row at the top");
        assert_eq!(m.item_at(m.x + 5.0, 390.0), Some(29), "the last item is in reach");
        assert_eq!(m.hover, m.item_at(m.x + 5.0, 200.0), "the item under the pointer lights");
        // A sub menu opens beside the item where it is shown.
        app.mouse_move(m.x + 5.0, 400.0 - 4.5 * 20.0);
        app.open_menu(&[0], vec!["A".into()], None);
        let sub = app.menu.clone().unwrap();
        assert_eq!((sub.level(), sub.y), (1, 400.0 - 5.0 * 20.0 - 4.0));
        app.escape();
        // The arrow rows scroll while the pointer rests on them.
        app.mouse_move(50.0, 100.0);
        app.open_menu(&[0], items(), None);
        app.mouse_move(m.x + 5.0, 395.0);
        app.scroll_menu_at_arrow(0.5);
        assert!(app.menu.as_ref().unwrap().scroll > 0.0);
        app.scroll_menu_at_arrow(60.0);
        assert_eq!(app.menu.as_ref().unwrap().scroll, 200.0, "stops at the end");
        app.mouse_move(m.x + 5.0, 5.0);
        app.scroll_menu_at_arrow(60.0);
        assert_eq!(app.menu.as_ref().unwrap().scroll, 0.0);
        app.escape();
        // The checked item is shown at once.
        app.open_menu(&[0], items(), Some(28));
        let m = app.menu.clone().unwrap();
        assert!((0..400).any(|y| m.item_at(m.x + 5.0, y as f32) == Some(28)));
        app.escape();
        // A menu that fits has no arrows and leaves the wheel alone.
        app.mouse_move(50.0, 0.0);
        app.open_menu(&[0], items()[..20].to_vec(), None);
        let m = app.menu.clone().unwrap();
        assert_eq!((m.item_at(m.x + 5.0, 10.0), m.item_at(m.x + 5.0, 390.0)), (Some(0), Some(19)));
        app.mouse_move(m.x + 5.0, 200.0);
        app.mouse_scroll(0.0, -1.0, true);
        assert_eq!(app.menu.as_ref().unwrap().scroll, 0.0);
    }

    /// Scrolled menus redraw like a complete frame.
    #[test]
    fn scrolled_menu_frames_match_full_renders() {
        let mut app = v2_app(vec![v2_ctrl("CtrlPanel", "Grid", crate::ctrl::Rect::new(0, 0, 400, 400), 0.0)]);
        app.mouse_move(50.0, 100.0);
        app.open_menu(&[0], (0..30).map(|i| format!("Item {i}")).collect(), None);
        for scale in [1.0f32, 1.5] {
            let _ = app.render_frame_with(scale, None);
            app.mouse_move(55.0, 200.0);
            app.mouse_scroll(0.0, -1.0, true);
            assert!(!app.dirty && app.needs_redraw(), "a scrolled menu redraws");
            let partial = app.render_frame_with(scale, None).clone();
            let full = crate::render_full(&app.skin, &mut app.fonts, &app.root, scale, None, app.menu.as_ref(), None, None);
            assert!(partial.data() == full.data(), "scale {scale}");
        }
    }

    /// [re:9c68e5]: second-generation menu items are picked on the
    /// release over the item pressed; a menu opened by the press picks
    /// the item a drag releases over.
    #[test]
    fn v2_menu_items_are_picked_on_release() {
        let picked = |ev: &[UiEvent]| ev.iter().find_map(|e| if let UiEvent::MenuSelected { index, .. } = e { Some(*index) } else { None });
        let mut app = v2_app(vec![v2_ctrl("CtrlPopupButton", "P", crate::ctrl::Rect::new(10, 10, 60, 20), 0.0)]);
        let item = |app: &App, i: usize| {
            let m = app.menu.as_ref().unwrap();
            (m.x + 10.0, m.y + 20.0 * i as f32 + 10.0)
        };
        let items = || vec!["One".to_string(), "Two".into(), crate::menu::slider_item(0.5), "Three".into()];
        // A click on the button opens the menu at the press; the release on
        // the button keeps it open.
        app.mouse_move(20.0, 20.0);
        app.mouse_down(MouseButton::Left);
        app.open_menu(&[0], items(), None);
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), None);
        assert!(app.menu.is_some());
        // A press on an item does nothing; the release over it picks it.
        let (x, y) = item(&app, 1);
        app.mouse_move(x, y);
        assert!(app.mouse_down(MouseButton::Left).is_empty());
        assert!(app.menu.is_some());
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), Some(1));
        assert!(app.menu.is_none());
        // Pressed on one item, released over another: nothing, still open.
        app.open_menu(&[0], items(), None);
        let (x, y) = item(&app, 0);
        app.mouse_move(x, y);
        app.mouse_down(MouseButton::Left);
        let (x, y) = item(&app, 3);
        app.mouse_move(x, y);
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), None);
        assert!(app.menu.is_some());
        // The slider item still sets its value on the press and the drag.
        let (x, y) = item(&app, 2);
        app.mouse_move(x, y);
        assert!(app.mouse_down(MouseButton::Left).iter().any(|e| matches!(e, UiEvent::MenuSlider { index: 2, .. })));
        assert!(app.mouse_move(x + 5.0, y).iter().any(|e| matches!(e, UiEvent::MenuSlider { index: 2, .. })));
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), None);
        assert!(app.menu.is_some());
        // A press outside closes it.
        app.mouse_move(390.0, 390.0);
        app.mouse_down(MouseButton::Left);
        app.mouse_up(MouseButton::Left);
        assert!(app.menu.is_none());
        // Press on the button, drag onto an item, release: picked.
        app.mouse_move(20.0, 20.0);
        app.mouse_down(MouseButton::Left);
        app.open_menu(&[0], items(), None);
        let (x, y) = item(&app, 3);
        app.mouse_move(x, y);
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), Some(3));
        // ... but not when released outside the items.
        app.mouse_move(20.0, 20.0);
        app.mouse_down(MouseButton::Left);
        app.open_menu(&[0], items(), None);
        app.mouse_move(390.0, 390.0);
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), None);
        assert!(app.menu.is_some());
        // A right-button release over an item does not pick it.
        let (x, y) = item(&app, 0);
        app.mouse_move(x, y);
        app.mouse_down(MouseButton::Right);
        assert_eq!(picked(&app.mouse_up(MouseButton::Right)), None);
        // Without the second-generation controls the press picks.
        app.v2_controls = false;
        app.open_menu(&[0], items(), None);
        app.mouse_move(x, y);
        assert_eq!(picked(&app.mouse_down(MouseButton::Left)), Some(0));
        assert!(app.menu.is_none());
        assert_eq!(picked(&app.mouse_up(MouseButton::Left)), None);
    }

    /// [re:081d3e]: option on a modulated transmod knob's centre moves
    /// the base alone; the modulation end stays (the depth follows), with
    /// the base snapping onto the end unless shift alone.
    #[test]
    fn v2_option_drags_of_the_base_keep_the_modulation_end() {
        let mut k = v2_ctrl("CtrlTransmodKnob", "T", crate::ctrl::Rect::new(10, 200, 40, 40), 0.6);
        k.set_attr("editingDepth", "true".into());
        k.set_attr("baseValue", "0.5".into());
        k.set_attr("modDepth", "0.2".into());
        let mut app = v2_app(vec![k.clone()]);
        let state = |app: &App| {
            let c = app.ctrl(&[0]).unwrap();
            (c.attr_f32("baseValue", 0.0), c.value * 2.0 - 1.0, c.attr_f32("modDepth", 0.0))
        };
        app.mods.alt = true;
        app.mouse_move(30.0, 220.0);
        app.mouse_down(MouseButton::Left);
        assert_eq!(app.ctrl(&[0]).unwrap().attr("dragPart"), Some("primary"));
        // 20 px down = −0.1 (away from the end the snap's offsets cancel).
        let ev = app.mouse_move(30.0, 240.0);
        let (b, d, md) = state(&app);
        assert!((last_value(&ev).unwrap() - b).abs() < 1e-6);
        assert!((b - 0.4).abs() < 1e-5 && (b + d - 0.7).abs() < 1e-5 && (md - d).abs() < 1e-6, "{b} {d}");
        // Up past the end: the base sticks to it (depth 0) ...
        app.mouse_move(30.0, 180.0);
        let (b, d, _) = state(&app);
        assert!((b - 0.7).abs() < 1e-5 && d.abs() < 1e-5, "{b} {d}");
        // ... and letting go of option mid-drag keeps the mode.
        app.mods.alt = false;
        app.mouse_move(30.0, 180.0);
        app.mouse_move(30.0, 220.0);
        let (b, d, _) = state(&app);
        assert!((b + d - 0.7).abs() < 1e-5, "{b} {d}");
        app.mouse_up(MouseButton::Left);
        assert_eq!(app.ctrl(&[0]).unwrap().attr("dragEnd"), None);
        // Without option the depth stays.
        let mut app = v2_app(vec![k.clone()]);
        app.mouse_move(30.0, 220.0);
        app.mouse_down(MouseButton::Left);
        app.mouse_move(30.0, 240.0);
        let (b, d, _) = state(&app);
        assert!((b - 0.4).abs() < 1e-5 && (d - 0.2).abs() < 1e-5, "{b} {d}");
        app.mouse_up(MouseButton::Left);
        // The wheel with option: the base alone, no snap.
        let mut app = v2_app(vec![k]);
        app.mods.alt = true;
        app.mouse_move(30.0, 220.0);
        let ev = app.mouse_scroll(0.0, 1.0, true);
        let (b, d, _) = state(&app);
        assert!((last_value(&ev).unwrap() - b).abs() < 1e-6);
        assert!((b - (0.5 + 1.0 / 150.0)).abs() < 1e-5 && (b + d - 0.7).abs() < 1e-5, "{b} {d}");
        assert!(app.ctrl(&[0]).unwrap().attr("dragEnd").is_some());
        app.mouse_move(30.0, 221.0);
        assert_eq!(app.ctrl(&[0]).unwrap().attr("dragEnd"), None);
    }

    /// With a source selected, a drag that starts on the depth ring around
    /// an unmodulated knob's track adds modulation (the depth); one on the
    /// track moves the base.
    #[test]
    fn transmod_knob_ring_drags_add_a_depth() {
        let mut k = v2_ctrl("CtrlTransmodKnob", "T", crate::ctrl::Rect::new(10, 200, 40, 40), 0.5);
        k.set_attr("editingDepth", "true".into());
        k.set_attr("baseValue", "0.5".into());
        k.set_attr("modDepth", "0".into());
        // The ring at the top (track 30 px across, centre (30, 220)).
        let mut app = v2_app(vec![k.clone()]);
        app.mouse_move(30.0, 202.0);
        app.mouse_down(MouseButton::Left);
        assert_eq!(app.ctrl(&[0]).unwrap().attr("dragPart"), None);
        app.mouse_move(30.0, 162.0);
        let c = app.ctrl(&[0]).unwrap();
        assert!(c.value > 0.5, "the depth grew: {}", c.value);
        assert!((c.attr_f32("baseValue", 0.0) - 0.5).abs() < 1e-6, "the base stayed");
        app.mouse_up(MouseButton::Left);
        // The track: the base.
        let mut app = v2_app(vec![k]);
        app.mouse_move(30.0, 210.0);
        app.mouse_down(MouseButton::Left);
        assert_eq!(app.ctrl(&[0]).unwrap().attr("dragPart"), Some("primary"));
    }

    #[test]
    fn escape_closes_an_open_menu() {
        let mut app = v2_app(vec![v2_ctrl("CtrlButton", "B", crate::ctrl::Rect::new(10, 10, 30, 30), 0.0)]);
        assert!(!app.escape());
        app.open_menu(&[0], vec!["One".into()], None);
        assert!(app.escape());
        assert!(app.menu.is_none());
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    fn text_box(name: &str, x: i32, text: &str) -> Ctrl {
        Ctrl { class: "CtrlTextBox".into(), name: name.into(), rect: Rect::new(x, 10, 100, 16), visible: true, enabled: true, text: text.into(), ..Ctrl::default() }
    }

    fn app(children: Vec<Ctrl>) -> App {
        let skin = Skin { dir: "/nonexistent".into(), ours: "/nonexistent".into(), theme: String::new(), styles: crate::style::StyleSheet::new(), cache: Default::default() };
        let root = Ctrl { class: "root".into(), rect: Rect::new(0, 0, 400, 400), visible: true, enabled: true, children, ..Ctrl::default() };
        App::new(skin, root)
    }

    fn click(app: &mut App, x: f32) -> Vec<UiEvent> {
        app.mouse_move(x, 18.0);
        let mut ev = app.mouse_down(MouseButton::Left);
        ev.extend(app.mouse_up(MouseButton::Left));
        ev
    }

    fn text(app: &App, i: usize) -> &str {
        &app.ctrl(&[i]).unwrap().text
    }

    #[test]
    fn a_click_edits_with_the_text_selected_and_typing_replaces_it() {
        let mut app = app(vec![text_box("A", 10, "Kick 1")]);
        click(&mut app, 50.0);
        assert!(app.is_editing());
        assert_eq!(app.edit_selection().as_deref(), Some("Kick 1"));
        assert_eq!(app.ctrl(&[0]).unwrap().attr(crate::edit::ANCHOR), Some("0"));
        assert_eq!(app.ctrl(&[0]).unwrap().attr(crate::edit::CARET), Some("6"));
        assert!(app.key_text("Snare"));
        assert_eq!(text(&app, 0), "Snare");
        let (ev, used) = app.key_named("Enter");
        assert!(used && !app.is_editing());
        assert!(matches!(&ev[..], [UiEvent::TextCommitted { text, .. }] if text == "Snare"));
        let c = app.ctrl(&[0]).unwrap();
        assert_eq!((c.attr("editing"), c.attr(crate::edit::CARET), c.attr(crate::edit::ANCHOR)), (None, None, None));
    }

    #[test]
    fn editing_repaints_the_box_alone() {
        let mut app = app(vec![text_box("A", 10, "Kick 1")]);
        click(&mut app, 50.0);
        app.render_frame_with(1.0, None);
        app.key_text("S");
        app.key_named("Left");
        app.edit_select_all();
        assert!(!app.dirty);
        assert!(!app.pending_damage().is_empty() && app.pending_damage().iter().all(|r| *r == Rect::new(10, 10, 100, 16)));
    }

    #[test]
    fn keys_move_the_caret_select_and_delete() {
        let mut app = app(vec![text_box("A", 10, "Hat open")]);
        app.begin_edit(&[0]);
        app.key_named("End");
        app.key_named("Left");
        app.key_text("-");
        assert_eq!(text(&app, 0), "Hat ope-n");
        app.key_named("Home");
        app.key_named("Delete");
        assert_eq!(text(&app, 0), "at ope-n");
        app.mods.shift = true;
        app.key_named("Right");
        app.key_named("Right");
        assert_eq!(app.edit_selection().as_deref(), Some("at"));
        app.mods.shift = false;
        app.key_named("Backspace");
        assert_eq!(text(&app, 0), " ope-n");
        app.mods.alt = true;
        app.key_named("Right");
        app.mods.alt = false;
        app.key_text("!");
        assert_eq!(text(&app, 0), " ope!-n");
        // Keys a text box has no use for are swallowed.
        assert_eq!(app.key_named("Up"), (Vec::new(), true));
        app.key_named("Escape");
        assert_eq!(text(&app, 0), "Hat open");
        assert!(!app.is_editing());
    }

    #[test]
    fn clipboard_commands_and_undo_work_on_the_selection() {
        let mut app = app(vec![text_box("A", 10, "Tom low")]);
        app.begin_edit(&[0]);
        app.key_named("End");
        app.mods.shift = true;
        app.mods.alt = true;
        app.key_named("Left");
        app.mods = Mods::default();
        assert_eq!(app.edit_cut().as_deref(), Some("low"));
        assert_eq!((text(&app, 0), app.edit_selection()), ("Tom ", None));
        app.key_text("high\n");
        assert_eq!(text(&app, 0), "Tom high");
        app.edit_undo(false);
        app.edit_undo(false);
        assert_eq!(text(&app, 0), "Tom low");
        app.edit_undo(true);
        assert_eq!(text(&app, 0), "Tom ");
        app.edit_select_all();
        assert_eq!(app.edit_selection().as_deref(), Some("Tom "));
    }

    #[test]
    fn the_mouse_places_the_caret_and_selects() {
        let mut app = app(vec![text_box("A", 10, "Clap wide")]);
        click(&mut app, 50.0);
        // A press in the box keeps the edit: at the far right the caret is
        // behind the text, at the left edge before it.
        std::thread::sleep(DOUBLE_CLICK);
        assert!(click(&mut app, 108.0).is_empty());
        assert!(app.is_editing());
        assert_eq!(app.ctrl(&[0]).unwrap().attr(crate::edit::CARET), Some("9"));
        assert_eq!(app.edit_selection(), None);
        // Dragging to the left edge selects everything before the caret.
        std::thread::sleep(DOUBLE_CLICK);
        app.mouse_move(108.0, 18.0);
        app.mouse_down(MouseButton::Left);
        app.mouse_move(11.0, 18.0);
        assert_eq!(app.edit_selection().as_deref(), Some("Clap wide"));
        app.mouse_up(MouseButton::Left);
        app.mouse_move(60.0, 18.0);
        assert_eq!(app.edit_selection().as_deref(), Some("Clap wide"));
        // Shift and a click extend the selection from its anchor.
        std::thread::sleep(DOUBLE_CLICK);
        click(&mut app, 11.0);
        assert_eq!(app.edit_selection(), None);
        app.mods.shift = true;
        std::thread::sleep(DOUBLE_CLICK);
        click(&mut app, 108.0);
        app.mods.shift = false;
        assert_eq!(app.edit_selection().as_deref(), Some("Clap wide"));
        // A double click selects the word under it.
        std::thread::sleep(DOUBLE_CLICK);
        click(&mut app, 14.0);
        click(&mut app, 14.0);
        assert_eq!(app.edit_selection().as_deref(), Some("Clap"));
        // A click outside commits.
        let ev = click(&mut app, 300.0);
        assert!(matches!(&ev[..], [UiEvent::TextCommitted { .. }]));
    }

    #[test]
    fn tab_commits_and_edits_the_next_text_box() {
        let mut hidden = text_box("H", 230, "hidden");
        hidden.visible = false;
        let mut label = text_box("L", 10, "label");
        label.class = "CtrlLabel".into();
        label.rect.y = 40;
        let mut app = app(vec![text_box("A", 10, "one"), hidden, text_box("B", 120, "two"), label]);
        app.begin_edit(&[0]);
        app.key_text("1");
        let (ev, used) = app.key_named("Tab");
        assert!(used && matches!(&ev[..], [UiEvent::TextCommitted { name, text, .. }] if name == "A" && text == "1"));
        assert_eq!(app.edit_selection().as_deref(), Some("two"));
        // Past the last one it starts over; with shift it goes back.
        app.key_named("Tab");
        assert_eq!(app.edit_selection().as_deref(), Some("1"));
        app.mods.shift = true;
        app.key_named("Tab");
        assert_eq!(app.edit_selection().as_deref(), Some("two"));
        // An inline edit box only commits.
        app.mods.shift = false;
        app.begin_edit(&[3]);
        app.key_named("Tab");
        assert!(!app.is_editing());
    }

    #[test]
    fn an_edited_box_draws_its_selection_and_caret() {
        let mut app = app(vec![text_box("A", 10, "Ride")]);
        let plain = crate::render_ctrl(&app.skin, &mut app.fonts, &app.root, 1.0);
        app.begin_edit(&[0]);
        let selected = crate::render_ctrl(&app.skin, &mut app.fonts, &app.root, 1.0);
        app.key_named("Home");
        let caret = crate::render_ctrl(&app.skin, &mut app.fonts, &app.root, 1.0);
        assert!(plain.data() != selected.data() && selected.data() != caret.data());
        // The caret is a black line at the text's start.
        let px = caret.pixel(13, 18).unwrap();
        assert_eq!((px.red(), px.green(), px.blue(), px.alpha()), (0, 0, 0, 255));
    }
}
