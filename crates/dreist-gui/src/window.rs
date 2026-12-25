//! Editor window: baseview for the native view and events, softbuffer to
//! present the tiny-skia frame.

use std::num::NonZeroU32;
use std::ptr::NonNull;

use baseview::{Event, EventStatus, MouseEvent, Size, Window, WindowEvent, WindowHandler, WindowOpenOptions, WindowScalePolicy};
use raw_window_handle as rwh;
use raw_window_handle_05 as rwh05;
use rwh05::{HasRawDisplayHandle, HasRawWindowHandle};

use crate::app::{App, MouseButton, UiEvent};

pub use baseview::WindowHandle;
pub use rwh05::HasRawWindowHandle as RawHandle;

/// Called with each UI event and once per frame (`None`) so the owner can
/// sync engine state into the control tree.
pub type Hook = Box<dyn FnMut(&mut App, Option<&UiEvent>) + Send>;

/// What the window drives: an [`App`] plus event/frame callbacks.
pub trait WindowApp: 'static {
    fn app(&mut self) -> &mut App;
    fn event(&mut self, ev: &UiEvent);
    /// Once per frame before drawing.
    fn frame(&mut self);
    /// Keys the app does not use are still consumed (a standalone app:
    /// passing them on makes AppKit beep). Plugins pass them to the host.
    fn captures_keys(&self) -> bool {
        false
    }
    fn render(&mut self, scale: f32) -> &tiny_skia::Pixmap {
        self.app().render_frame_with(scale, None)
    }
}

/// A [`WindowApp`] as the target of keys ([`crate::keys::key_down`]).
struct Via<'a, T: WindowApp>(&'a mut T);

impl<T: WindowApp> crate::keys::Target for Via<'_, T> {
    fn app(&mut self) -> &mut App {
        self.0.app()
    }
    fn event(&mut self, ev: &UiEvent) {
        self.0.event(ev);
    }
}

/// An [`App`] with a [`Hook`].
pub struct Hooked(pub App, pub Hook);

impl WindowApp for Hooked {
    fn app(&mut self) -> &mut App {
        &mut self.0
    }
    fn event(&mut self, ev: &UiEvent) {
        (self.1)(&mut self.0, Some(ev));
    }
    fn frame(&mut self) {
        (self.1)(&mut self.0, None);
    }
}

/// Adapts a baseview window's rwh 0.5 handle to the rwh 0.6 traits
/// softbuffer needs.
struct Handles {
    window: rwh::RawWindowHandle,
    display: rwh::RawDisplayHandle,
}

impl rwh::HasWindowHandle for Handles {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        Ok(unsafe { rwh::WindowHandle::borrow_raw(self.window) })
    }
}

impl rwh::HasDisplayHandle for Handles {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        Ok(unsafe { rwh::DisplayHandle::borrow_raw(self.display) })
    }
}

fn handles(window: &Window) -> Option<Handles> {
    match window.raw_window_handle() {
        rwh05::RawWindowHandle::AppKit(h) => {
            let view = NonNull::new(h.ns_view)?;
            Some(Handles { window: rwh::RawWindowHandle::AppKit(rwh::AppKitWindowHandle::new(view)), display: rwh::RawDisplayHandle::AppKit(rwh::AppKitDisplayHandle::new()) })
        }
        rwh05::RawWindowHandle::Win32(h) => {
            let hwnd = std::num::NonZeroIsize::new(h.hwnd as isize)?;
            Some(Handles { window: rwh::RawWindowHandle::Win32(rwh::Win32WindowHandle::new(hwnd)), display: rwh::RawDisplayHandle::Windows(rwh::WindowsDisplayHandle::new()) })
        }
        rwh05::RawWindowHandle::Xlib(h) => {
            // The window's own X connection (softbuffer opens one of its
            // own without it).
            let d = match window.raw_display_handle() {
                rwh05::RawDisplayHandle::Xlib(d) => rwh::XlibDisplayHandle::new(NonNull::new(d.display), d.screen),
                _ => rwh::XlibDisplayHandle::new(None, 0),
            };
            Some(Handles { window: rwh::RawWindowHandle::Xlib(rwh::XlibWindowHandle::new(h.window)), display: rwh::RawDisplayHandle::Xlib(d) })
        }
        _ => None,
    }
}

/// Windows: a press in the editor gives its window the keyboard focus
/// ([`take_keyboard_focus`]).
static CLICK_FOCUS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a press in the editor takes the keyboard focus (Windows). The
/// standalone app turns it on: its editor is a child of the app's own
/// window, which keeps the focus and drops the keys otherwise. Plugins
/// leave it off, so the host keeps its shortcuts.
pub fn take_keyboard_focus(on: bool) {
    CLICK_FOCUS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Dreist #301: what the window does with the keyboard focus as a text
/// edit starts or ends ([`EditFocus::update`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusStep {
    Keep,
    /// Take it (Windows), noting the window that had it.
    Take,
    /// Give it back to that window.
    Return(isize),
}

/// A plugin's editor on Windows gets no keys of its own unless its window
/// has the keyboard focus, which hosts keep in their own windows (only
/// some pass keys on, see [`crate::hostkeys`]). While a text box is edited
/// the window takes the focus and then gives it back, so the host keeps its
/// shortcuts. Keys that arrive at the window itself then win over the
/// host's copies of them.
#[derive(Debug, Default)]
struct EditFocus {
    editing: bool,
    from: Option<isize>,
    native: bool,
}

impl EditFocus {
    /// Each frame: whether a text box is edited, whether the window has
    /// the focus, and whether it takes the focus on every press anyway
    /// (the standalone, [`take_keyboard_focus`]).
    fn update(&mut self, editing: bool, focused: bool, standalone: bool) -> FocusStep {
        if editing == self.editing {
            return FocusStep::Keep;
        }
        self.editing = editing;
        self.native = false;
        if editing { if standalone || focused { FocusStep::Keep } else { FocusStep::Take } } else { self.from.take().map_or(FocusStep::Keep, FocusStep::Return) }
    }

    /// The window that had the focus before [`FocusStep::Take`].
    #[cfg_attr(not(windows), allow(dead_code))]
    fn taken(&mut self, from: isize) {
        self.from = Some(from);
    }

    /// A key reached the window itself during the edit.
    fn native_key(&mut self) {
        self.native = self.editing;
    }

    /// Whether the keys the host passes still count.
    fn host_keys_wanted(&self) -> bool {
        !self.native
    }
}

struct Handler<T: WindowApp> {
    app: T,
    surface: Option<softbuffer::Surface<Handles, Handles>>,
    scale: f64,
    physical: (u32, u32),
    /// The cursor last applied.
    cursor: crate::cursor::Cursor,
    /// Frame counts and render time over each second: [`App::ui_load`],
    /// printed with `DREIST_GUI_STATS=1`.
    stats: FrameStats,
    /// The least time between two frames drawn without input (see
    /// [`pace`]), when the last one was drawn, and whether an input event
    /// arrived since.
    pace: std::time::Duration,
    drawn_at: std::time::Instant,
    input: bool,
    /// What the last full frame took to draw (see [`resize_pace`]).
    full_cost: std::time::Duration,
    /// The keyboard focus during text edits (#301).
    edit_focus: EditFocus,
}

/// The share of a core that frames nobody asked for (meters, playheads,
/// animations) may take, and the slowest they are then drawn.
const ANIMATION_SHARE: f64 = 0.25;
const SLOWEST_FRAME: std::time::Duration = std::time::Duration::from_millis(100);

/// The least time between two frames drawn without input, when one takes
/// `cost` to draw: none while every display frame fits in
/// [`ANIMATION_SHARE`] of a core, else what keeps them within it (at most
/// [`SLOWEST_FRAME`]). The audio thread shares the cores with these frames.
fn pace(cost: std::time::Duration) -> std::time::Duration {
    let spaced = cost.div_f64(ANIMATION_SHARE);
    if spaced <= std::time::Duration::from_micros(16_667) { std::time::Duration::ZERO } else { spaced.min(SLOWEST_FRAME) }
}

/// The share of a core a live sizer drag's frames may take: every step is a
/// new window size and so a full frame, and the pointer moves faster than
/// large frames draw, so unpaced frames keep a core busy (and the audio
/// thread waiting for one on small machines).
const RESIZE_SHARE: f64 = 0.5;

/// The least time between two frames drawn during a sizer drag, when a full
/// frame takes `full_cost`: none while they fit in [`RESIZE_SHARE`] of a core
/// at the display rate, else what keeps them within it (at most
/// [`SLOWEST_FRAME`]). The window itself follows the pointer at once.
fn resize_pace(full_cost: std::time::Duration) -> std::time::Duration {
    let spaced = full_cost.div_f64(RESIZE_SHARE);
    if spaced <= std::time::Duration::from_micros(16_667) { std::time::Duration::ZERO } else { spaced.min(SLOWEST_FRAME) }
}

/// What the window's frames did over the last second (a diagnostic).
struct FrameStats {
    since: std::time::Instant,
    frames: u32,
    idle: u32,
    held: u32,
    full: u32,
    partial: u32,
    resizes: u32,
    busy: std::time::Duration,
    print: bool,
}

impl FrameStats {
    fn new(print: bool) -> FrameStats {
        FrameStats { since: std::time::Instant::now(), frames: 0, idle: 0, held: 0, full: 0, partial: 0, resizes: 0, busy: std::time::Duration::ZERO, print }
    }

    /// Each second: the share of a core the frames took (and the counts
    /// printed when asked for), and the mean time of a drawn frame.
    fn report(&mut self) -> Option<(f32, std::time::Duration)> {
        let t = self.since.elapsed();
        if t.as_secs_f64() < 1.0 {
            return None;
        }
        let share = (self.busy.as_secs_f64() / t.as_secs_f64()) as f32;
        if self.print {
            eprintln!(
                "gui: {} frames/s, {} idle, {} held, {} full, {} partial, {} resizes, {:.1} % of a core",
                self.frames,
                self.idle,
                self.held,
                self.full,
                self.partial,
                self.resizes,
                share * 100.0
            );
        }
        let cost = self.busy.checked_div(self.full + self.partial).unwrap_or_default();
        *self = FrameStats::new(self.print);
        Some((share, cost))
    }
}

impl<T: WindowApp> Handler<T> {
    fn frame(&mut self, window: &mut Window) {
        self.app.frame();
        // Live UI scale changes ([re:2fbdeb] + host resize).
        if std::mem::take(&mut self.app.app().resize_request) {
            let (w, h) = self.app.app().size();
            let ui = self.app.app().ui_scale.max(0.25) as f64;
            window.resize(Size::new(w as f64 * ui, h as f64 * ui));
            self.app.app().dirty = true;
            self.stats.resizes += 1;
            self.input = true;
        }
        if !self.app.app().needs_redraw() {
            self.stats.idle += 1;
            return;
        }
        let scale = self.scale as f32;
        if self.surface.is_none() {
            return;
        }
        // Costly frames nobody asked for wait their turn; what they would
        // have drawn stays pending.
        if !self.input && self.drawn_at.elapsed() < self.pace {
            self.stats.held += 1;
            return;
        }
        // During a sizer drag the window follows the pointer at once, but its
        // full frames wait their turn (see [`resize_pace`]); the last one
        // pending is drawn as soon as it may be, or when the drag ends.
        if self.app.app().live_resizing() && self.drawn_at.elapsed() < resize_pace(self.full_cost) {
            self.stats.held += 1;
            return;
        }
        self.input = false;
        self.drawn_at = std::time::Instant::now();
        let drawn_at = self.drawn_at;
        let ui = self.app.app().ui_scale.max(0.25);
        self.app.render(scale * ui);
        // The device pixels the frame changed, when not all of them (every
        // pixel a rectangle touches, at fractional scales).
        let damage: Option<Vec<(u32, u32, u32, u32)>> = {
            let app = self.app.app();
            app.frame_damage.as_ref().map(|rs| rs.iter().filter_map(|&r| crate::device_cover(&app.root, scale * ui, r)).collect())
        };
        match damage {
            Some(_) => self.stats.partial += 1,
            None => self.stats.full += 1,
        }
        let Some(pm) = self.app.app().last_frame() else { return };
        let Some(surface) = self.surface.as_mut() else { return };
        // Debug aid: DREIST_GUI_DUMP=path.png saves each presented frame.
        if let Ok(p) = std::env::var("DREIST_GUI_DUMP") {
            let _ = pm.save_png(p);
        }
        let (w, h) = (pm.width(), pm.height());
        let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else { return };
        if surface.resize(nw, nh).is_err() {
            return;
        }
        let Ok(mut buf) = surface.buffer_mut() else { return };
        // Opaque backdrop, so premultiplied == straight: RGBA bytes to ARGB
        // with alpha 0xff (a form the compiler vectorizes). The alpha byte
        // matters on X11, where the window has a 32-bit visual and a
        // compositor would show alpha 0 as transparent.
        let convert = |d: &mut [u32], s: &[u8]| {
            for (d, s) in d.iter_mut().zip(s.as_chunks::<4>().0) {
                let v = u32::from_le_bytes(*s);
                *d = 0xff00_0000 | (v & 0xff) << 16 | (v & 0xff00) | ((v >> 16) & 0xff);
            }
        };
        // A buffer that still holds the last frame only needs the changed
        // pixels converted and sent (a moving playhead, a meter), not the
        // whole window every frame.
        let partial = damage.filter(|_| buf.age() == 1 && self.physical == (w, h));
        match partial {
            Some(rects) => {
                let stride = w as usize;
                let mut sent = Vec::with_capacity(rects.len());
                for &(x, y, rw, rh) in &rects {
                    let (x, rw) = (x as usize, rw as usize);
                    for row in y as usize..(y + rh) as usize {
                        let o = row * stride + x;
                        convert(&mut buf[o..o + rw], &pm.data()[o * 4..(o + rw) * 4]);
                    }
                    if let (Some(rw), Some(rh)) = (NonZeroU32::new(rw as u32), NonZeroU32::new(rh)) {
                        sent.push(softbuffer::Rect { x: x as u32, y, width: rw, height: rh });
                    }
                }
                if !sent.is_empty() {
                    let _ = buf.present_with_damage(&sent);
                }
            }
            None => {
                convert(&mut buf, pm.data());
                let _ = buf.present();
                self.full_cost = drawn_at.elapsed();
            }
        }
        self.physical = (w, h);
    }

    fn dispatch(&mut self, events: Vec<UiEvent>) {
        for e in &events {
            self.app.event(e);
        }
    }

    /// A shortcut while a text box is edited ([re:f26c4b]): cut, copy,
    /// paste, select all, undo and redo (shift, or Y off macOS).
    fn edit_shortcut(&mut self, key: &str) {
        let app = self.app.app();
        let shift = app.mods.shift;
        match key {
            "a" => app.edit_select_all(),
            "c" => {
                if let Some(s) = app.edit_selection() {
                    crate::clipboard::set(&s);
                }
            }
            "x" => {
                if let Some(s) = app.edit_cut() {
                    crate::clipboard::set(&s);
                }
            }
            "v" => {
                if let Some(s) = crate::clipboard::get() {
                    app.key_text(&s);
                }
            }
            "z" => app.edit_undo(shift),
            "y" if !cfg!(target_os = "macos") => app.edit_undo(true),
            _ => {}
        }
    }

    /// A key from the window or the host: `Some` when the key goes back to
    /// the host as that status, `None` when the editor used it.
    fn keyboard(&mut self, k: keyboard_types::KeyboardEvent) -> Option<EventStatus> {
        if k.state != keyboard_types::KeyState::Down {
            return Some(if self.app.app().is_editing() { EventStatus::Captured } else { EventStatus::Ignored });
        }
        let key = match &k.key {
            keyboard_types::Key::Character(s) => crate::keys::Key::Char { text: s.clone(), shortcut: shortcut_key(s, k.code, k.location, k.modifiers) },
            other => crate::keys::Key::Named(match other {
                keyboard_types::Key::Enter => "Enter",
                keyboard_types::Key::Escape => "Escape",
                keyboard_types::Key::Backspace => "Backspace",
                keyboard_types::Key::Delete => "Delete",
                keyboard_types::Key::ArrowLeft => "Left",
                keyboard_types::Key::ArrowRight => "Right",
                keyboard_types::Key::ArrowUp => "Up",
                keyboard_types::Key::ArrowDown => "Down",
                keyboard_types::Key::Home => "Home",
                keyboard_types::Key::End => "End",
                keyboard_types::Key::Tab => "Tab",
                _ => "",
            }),
        };
        let captures = self.app.captures_keys();
        match crate::keys::key_down(&mut Via(&mut self.app), &key, captures) {
            crate::keys::Keyed::Used => {}
            crate::keys::Keyed::Captured => return Some(EventStatus::Captured),
            crate::keys::Keyed::Ignored => return Some(EventStatus::Ignored),
            crate::keys::Keyed::Edit(key) => {
                if let Some(key) = key {
                    self.edit_shortcut(&key);
                }
                return Some(EventStatus::Captured);
            }
        }
        None
    }

    /// The keys the host passed the editor instead of the window
    /// ([`crate::hostkeys`]), and whether it should pass the next ones.
    fn host_keys(&mut self) {
        let keys = self.app.app().host_keys.clone();
        let taken = keys.take();
        let wanted = self.edit_focus.host_keys_wanted();
        for key in taken.into_iter().filter(|_| wanted) {
            if let Some(k) = host_keyboard_event(key) {
                self.input = true;
                self.app.app().mods = mods_from(k.modifiers, cfg!(target_os = "macos"));
                self.keyboard(k);
            }
        }
        keys.set_editing(self.app.app().is_editing());
        keys.set_list(self.app.app().list_keys());
    }

    /// Take or give back the keyboard focus as a text edit starts or ends
    /// ([`EditFocus`], Windows).
    fn follow_edit_focus(&mut self, window: &mut Window) {
        let editing = self.app.app().is_editing();
        let standalone = CLICK_FOCUS.load(std::sync::atomic::Ordering::Relaxed);
        // Only Windows answers `has_focus` (the X11 window panics on it), and only Windows acts on it.
        let focused = !cfg!(windows) || window.has_focus();
        match self.edit_focus.update(editing, focused, standalone) {
            FocusStep::Keep => {}
            #[cfg(windows)]
            FocusStep::Take => {
                let from = window.take_focus();
                self.edit_focus.taken(from);
            }
            #[cfg(windows)]
            FocusStep::Return(to) => window.return_focus(to),
            #[cfg(not(windows))]
            FocusStep::Take | FocusStep::Return(_) => {}
        }
    }

    /// Ask for the tooltip of the control under the pointer.
    fn tooltip(&mut self) {
        let path = self.app.app().tooltip_target();
        self.app.event(&UiEvent::ToolTip { path });
    }
}

/// A closed window takes no more keys from the host.
impl<T: WindowApp> Drop for Handler<T> {
    fn drop(&mut self) {
        self.app.app().host_keys.set_editing(false);
        self.app.app().host_keys.set_list(false);
    }
}

impl<T: WindowApp> WindowHandler for Handler<T> {
    fn on_frame(&mut self, window: &mut Window) {
        let started = std::time::Instant::now();
        // A text box being edited takes the keys with command ahead of
        // the menus ([re:f26c4b]).
        window.set_key_equivalents(self.app.app().is_editing());
        self.host_keys();
        self.follow_edit_focus(window);
        self.frame(window);
        self.stats.frames += 1;
        self.stats.busy += started.elapsed();
        if let Some((share, cost)) = self.stats.report() {
            self.app.app().ui_load = Some(share);
            self.pace = pace(cost);
        }
    }

    fn on_event(&mut self, window: &mut Window, event: Event) -> EventStatus {
        self.input = true;
        let set_mods = |app: &mut App, m: keyboard_types::Modifiers| app.mods = mods_from(m, cfg!(target_os = "macos"));
        match &event {
            Event::Mouse(
                MouseEvent::CursorMoved { modifiers, .. } | MouseEvent::ButtonPressed { modifiers, .. } | MouseEvent::ButtonReleased { modifiers, .. } | MouseEvent::WheelScrolled { modifiers, .. },
            ) => set_mods(self.app.app(), *modifiers),
            Event::Keyboard(k) => {
                // Option alone changes the transmod cursor under the
                // pointer at once, not at the next move.
                let alt = self.app.app().mods.alt;
                set_mods(self.app.app(), k.modifiers);
                // X11 reports the state from before the key itself.
                if k.key == keyboard_types::Key::Alt {
                    self.app.app().mods.alt = k.state == keyboard_types::KeyState::Down;
                }
                if self.app.app().mods.alt != alt {
                    self.app.app().modifiers_changed();
                    self.apply_cursor(window);
                }
            }
            _ => {}
        }
        match event {
            Event::Mouse(MouseEvent::CursorMoved { position, .. }) => {
                let ui = self.app.app().ui_scale.max(0.25);
                let ev = self.app.app().mouse_move(position.x as f32 / ui, position.y as f32 / ui);
                self.dispatch(ev);
                self.tooltip();
                // A drag left the window with files to give: the OS drag.
                if let Some(files) = self.app.app().drag_out.take() {
                    let view = match window.raw_window_handle() {
                        rwh05::RawWindowHandle::AppKit(h) => h.ns_view,
                        rwh05::RawWindowHandle::Win32(h) => h.hwnd,
                        _ => std::ptr::null_mut(),
                    };
                    if crate::dragout::begin(view, &files) {
                        self.app.app().end_press();
                    }
                }
            }
            Event::Mouse(MouseEvent::ButtonPressed { button, .. }) => {
                if cfg!(windows) && CLICK_FOCUS.load(std::sync::atomic::Ordering::Relaxed) && !window.has_focus() {
                    window.focus();
                }
                let b = if button == baseview::MouseButton::Right { MouseButton::Right } else { MouseButton::Left };
                let ev = self.app.app().mouse_down(b);
                self.dispatch(ev);
                self.tooltip();
            }
            Event::Mouse(MouseEvent::ButtonReleased { button, .. }) => {
                let b = if button == baseview::MouseButton::Right { MouseButton::Right } else { MouseButton::Left };
                let ev = self.app.app().mouse_up(b);
                self.dispatch(ev);
            }
            Event::Mouse(MouseEvent::CursorLeft) => {
                self.app.app().mouse_left();
            }
            Event::Mouse(MouseEvent::WheelScrolled { delta, .. }) => {
                // Both axes: scroll containers take a sideways trackpad
                // swipe as such; other controls get the dominant axis
                // (the mixer's channel scroller has no scroll bar).
                let (dx, dy, lines) = match delta {
                    baseview::ScrollDelta::Lines { x, y } => (x, y, true),
                    baseview::ScrollDelta::Pixels { x, y } => (x, y, false),
                };
                let ev = self.app.app().mouse_scroll(dx, dy, lines);
                self.dispatch(ev);
                self.tooltip();
            }
            Event::Keyboard(k) => {
                self.edit_focus.native_key();
                if let Some(status) = self.keyboard(k) {
                    return status;
                }
            }
            Event::Mouse(MouseEvent::DragEntered { position, data, .. } | MouseEvent::DragMoved { position, data, .. }) => {
                let baseview::DropData::Files(files) = data else { return EventStatus::Ignored };
                let ui = self.app.app().ui_scale.max(0.25);
                let ev = self.app.app().files(position.x as f32 / ui, position.y as f32 / ui, files, false);
                self.dispatch(ev);
                self.apply_cursor(window);
                return EventStatus::AcceptDrop(baseview::DropEffect::Copy);
            }
            Event::Mouse(MouseEvent::DragDropped { position, data, .. }) => {
                let baseview::DropData::Files(files) = data else { return EventStatus::Ignored };
                let ui = self.app.app().ui_scale.max(0.25);
                let ev = self.app.app().files(position.x as f32 / ui, position.y as f32 / ui, files, true);
                self.dispatch(ev);
                self.app.app().cursor = crate::cursor::Cursor::Arrow;
                self.apply_cursor(window);
                return EventStatus::AcceptDrop(baseview::DropEffect::Copy);
            }
            Event::Window(WindowEvent::Resized(info)) => {
                self.scale = info.scale();
                let l = info.logical_size();
                let app = self.app.app();
                let ui = app.ui_scale.max(0.25) as f64;
                app.resize((l.width / ui).round() as i32, (l.height / ui).round() as i32);
                app.dirty = true;
            }
            // Windows lost the window's pixels (shown, uncovered): only a full
            // frame puts them all back.
            Event::Window(WindowEvent::Exposed) => {
                self.app.app().dirty = true;
            }
            _ => return EventStatus::Ignored,
        }
        self.apply_cursor(window);
        EventStatus::Captured
    }
}

/// A key the host passed ([`crate::hostkeys::HostKey`]) as the window's
/// key event, or `None` for a key the editor has no use for.
fn host_keyboard_event(key: crate::hostkeys::HostKey) -> Option<keyboard_types::KeyboardEvent> {
    use crate::hostkeys::{modifier, vk};
    use keyboard_types::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers};
    let mut modifiers = Modifiers::empty();
    let mac = cfg!(target_os = "macos");
    for (bit, m) in [
        (modifier::SHIFT, Modifiers::SHIFT),
        (modifier::ALT, Modifiers::ALT),
        (modifier::COMMAND, if mac { Modifiers::META } else { Modifiers::CONTROL }),
        (modifier::CONTROL, if mac { Modifiers::CONTROL } else { Modifiers::META }),
    ] {
        if key.modifiers & bit != 0 {
            modifiers |= m;
        }
    }
    let named = match key.key_code {
        vk::BACK => Some((Key::Backspace, Code::Backspace)),
        vk::TAB => Some((Key::Tab, Code::Tab)),
        vk::RETURN | vk::ENTER => Some((Key::Enter, Code::Enter)),
        vk::ESCAPE => Some((Key::Escape, Code::Escape)),
        vk::END => Some((Key::End, Code::End)),
        vk::HOME => Some((Key::Home, Code::Home)),
        vk::LEFT => Some((Key::ArrowLeft, Code::ArrowLeft)),
        vk::UP => Some((Key::ArrowUp, Code::ArrowUp)),
        vk::RIGHT => Some((Key::ArrowRight, Code::ArrowRight)),
        vk::DOWN => Some((Key::ArrowDown, Code::ArrowDown)),
        vk::DELETE => Some((Key::Delete, Code::Delete)),
        vk::SPACE => Some((Key::Character(" ".into()), Code::Space)),
        _ => None,
    };
    let (key_value, code) = match named {
        Some(n) => n,
        None => {
            // Ctrl+letter can arrive as its control code.
            let c = match key.character {
                0 => return None,
                c @ 1..=26 => u16::from(b'a') + c - 1,
                c => c,
            };
            let ch = char::decode_utf16([c]).next()?.ok()?;
            if ch.is_control() {
                return None;
            }
            let lower = ch.to_ascii_lowercase();
            let code = match lower {
                'a'..='z' => format!("Key{}", lower.to_ascii_uppercase()).parse().unwrap_or(Code::Unidentified),
                '0'..='9' => format!("Digit{lower}").parse().unwrap_or(Code::Unidentified),
                _ => Code::Unidentified,
            };
            (Key::Character(ch.to_string()), code)
        }
    };
    Some(KeyboardEvent { state: if key.down { KeyState::Down } else { KeyState::Up }, key: key_value, code, location: Location::Standard, modifiers, repeat: false, is_composing: false })
}

/// The app's modifier set for the platform's keys: the shortcut modifier
/// (`cmd`) is Command on macOS and Ctrl elsewhere, where `ctrl` is the
/// Windows / Super key.
fn mods_from(m: keyboard_types::Modifiers, mac: bool) -> crate::app::Mods {
    use keyboard_types::Modifiers as M;
    let (cmd, ctrl) = if mac { (M::META, M::CONTROL) } else { (M::CONTROL, M::META) };
    crate::app::Mods { shift: m.contains(M::SHIFT), cmd: m.contains(cmd), alt: m.contains(M::ALT), ctrl: m.contains(ctrl) }
}

/// The name `App::shortcut` takes for a typed character, or `None` when the
/// key is no shortcut key: the keypad's keys are not the main block's, and
/// with Option / Alt or Ctrl held the character is the layout's third level
/// (`®` for `r`) or a control code, so the key's position names it.
fn shortcut_key(typed: &str, code: keyboard_types::Code, location: keyboard_types::Location, m: keyboard_types::Modifiers) -> Option<String> {
    use keyboard_types::Code as C;
    if location == keyboard_types::Location::Numpad {
        return None;
    }
    if m.intersects(keyboard_types::Modifiers::ALT | keyboard_types::Modifiers::CONTROL) {
        const LETTERS: [C; 26] = [
            C::KeyA,
            C::KeyB,
            C::KeyC,
            C::KeyD,
            C::KeyE,
            C::KeyF,
            C::KeyG,
            C::KeyH,
            C::KeyI,
            C::KeyJ,
            C::KeyK,
            C::KeyL,
            C::KeyM,
            C::KeyN,
            C::KeyO,
            C::KeyP,
            C::KeyQ,
            C::KeyR,
            C::KeyS,
            C::KeyT,
            C::KeyU,
            C::KeyV,
            C::KeyW,
            C::KeyX,
            C::KeyY,
            C::KeyZ,
        ];
        const DIGITS: [C; 10] = [C::Digit0, C::Digit1, C::Digit2, C::Digit3, C::Digit4, C::Digit5, C::Digit6, C::Digit7, C::Digit8, C::Digit9];
        if let Some(i) = LETTERS.iter().position(|c| *c == code) {
            return Some(((b'a' + i as u8) as char).to_string());
        }
        if let Some(i) = DIGITS.iter().position(|c| *c == code) {
            return Some(((b'0' + i as u8) as char).to_string());
        }
        match code {
            C::Comma => return Some(",".into()),
            C::Space => return Some(" ".into()),
            _ => {}
        }
    }
    Some(typed.to_lowercase())
}

impl<T: WindowApp> Handler<T> {
    fn apply_cursor(&mut self, window: &mut Window) {
        let want = self.app.app().cursor.clone();
        if want != self.cursor {
            crate::cursor::apply(&want, &dreist_formats::paths::ui_dir().join("Cursors"));
            #[cfg(target_os = "linux")]
            window.set_mouse_cursor(crate::cursor::system(&want));
            #[cfg(target_os = "windows")]
            crate::cursor::apply_windows(&want, &dreist_formats::paths::ui_dir().join("Cursors"), window);
            #[cfg(target_os = "macos")]
            let _ = window;
            self.cursor = want;
        }
    }
}

fn options<T: WindowApp>(app: &mut T, title: &str, scale: WindowScalePolicy) -> WindowOpenOptions {
    let (w, h) = app.app().size();
    let ui = app.app().ui_scale.max(0.25) as f64;
    WindowOpenOptions { title: title.into(), size: Size::new(w as f64 * ui, h as f64 * ui), min_size: None, scale, gl_config: None }
}

fn build<T: WindowApp>(app: T) -> impl FnOnce(&mut Window) -> Handler<T> + Send + 'static {
    // The app is created on the caller's thread and only used on the
    // window thread afterwards.
    struct SendApp<T>(T);
    unsafe impl<T> Send for SendApp<T> {}
    let pack = SendApp(app);
    move |window: &mut Window| {
        let pack = pack;
        let SendApp(app) = pack;
        let surface = handles(window).and_then(|h| {
            let h2 = Handles { window: h.window, display: h.display };
            let ctx = softbuffer::Context::new(h).ok()?;
            softbuffer::Surface::new(&ctx, h2).ok()
        });
        Handler {
            app,
            surface,
            scale: 1.0,
            physical: (0, 0),
            cursor: crate::cursor::Cursor::Arrow,
            stats: FrameStats::new(std::env::var_os("DREIST_GUI_STATS").is_some()),
            pace: std::time::Duration::ZERO,
            drawn_at: std::time::Instant::now(),
            input: true,
            full_cost: std::time::Duration::ZERO,
            edit_focus: EditFocus::default(),
        }
    }
}

/// Open the editor inside a host-provided parent view, at the host's scale
/// factor 1 (see [`open_parented_scaled`]).
pub fn open_parented<P: HasRawWindowHandle, T: WindowApp>(parent: &P, app: T) -> baseview::WindowHandle {
    open_parented_scaled(parent, app, 1.0)
}

/// Open the editor inside a host-provided parent view. `scale` is the
/// host's scale factor (nih-plug's `Editor::set_scale_factor`; 1 when the
/// host gave none). On Windows and Linux the host sizes the parent view
/// from the editor's size times that factor, so the window takes the same
/// factor rather than the system's: at another system scale (an X11
/// desktop at 192 dpi, say) the editor would otherwise be drawn larger or
/// smaller than the view that holds it. macOS scales by itself.
pub fn open_parented_scaled<P: HasRawWindowHandle, T: WindowApp>(parent: &P, mut app: T, scale: f64) -> baseview::WindowHandle {
    let policy = if cfg!(target_os = "macos") { WindowScalePolicy::SystemScaleFactor } else { WindowScalePolicy::ScaleFactor(scale.max(0.25)) };
    let opts = options(&mut app, dreist_formats::profile::get().product, policy);
    Window::open_parented(parent, opts, build(app))
}

/// Open a top-level window and run until it is closed.
pub fn open_blocking<T: WindowApp>(mut app: T, title: &str) {
    let opts = options(&mut app, title, WindowScalePolicy::SystemScaleFactor);
    Window::open_blocking(opts, build(app));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Dreist #301: a plugin's text box being edited takes the keyboard
    /// from the host window and gives it back when the edit ends. The
    /// standalone, which takes it on every press, and a window that has it
    /// already change nothing.
    #[test]
    fn text_edits_take_the_keyboard_and_give_it_back() {
        let mut f = EditFocus::default();
        assert_eq!(f.update(false, false, false), FocusStep::Keep);
        assert_eq!(f.update(true, false, false), FocusStep::Take);
        f.taken(77);
        assert_eq!(f.update(true, true, false), FocusStep::Keep);
        assert_eq!(f.update(false, true, false), FocusStep::Return(77));
        assert_eq!(f.update(false, true, false), FocusStep::Keep);
        // Focused already: nothing to give back.
        assert_eq!(f.update(true, true, false), FocusStep::Keep);
        assert_eq!(f.update(false, true, false), FocusStep::Keep);
        // The standalone.
        assert_eq!(f.update(true, false, true), FocusStep::Keep);
        // While the window's own keys arrive, the host's copies are dropped.
        let mut f = EditFocus::default();
        f.update(true, false, false);
        assert!(f.host_keys_wanted());
        f.native_key();
        assert!(!f.host_keys_wanted());
        f.update(false, false, false);
        assert!(f.host_keys_wanted(), "a new edit starts over");
    }

    #[test]
    fn shortcut_modifier_is_command_on_macos_and_ctrl_elsewhere() {
        use keyboard_types::Modifiers as M;
        let mac = mods_from(M::META | M::SHIFT, true);
        assert!(mac.cmd && mac.shift && !mac.ctrl && !mac.alt);
        assert!(mods_from(M::CONTROL, true).ctrl && !mods_from(M::CONTROL, true).cmd);
        let other = mods_from(M::CONTROL | M::ALT, false);
        assert!(other.cmd && other.alt && !other.ctrl);
        assert!(mods_from(M::META, false).ctrl && !mods_from(M::META, false).cmd);
    }

    #[test]
    fn shortcut_keys_are_named_by_position_under_alt_and_skip_the_keypad() {
        use keyboard_types::{Code, Location, Modifiers as M};
        let key = |typed, code, location, m| shortcut_key(typed, code, location, m);
        assert_eq!(key("R", Code::KeyR, Location::Standard, M::SHIFT).as_deref(), Some("r"));
        // Option changes the character, not the key.
        assert_eq!(key("\u{ae}", Code::KeyR, Location::Standard, M::ALT).as_deref(), Some("r"));
        assert_eq!(key("\u{f8}", Code::KeyO, Location::Standard, M::ALT | M::META).as_deref(), Some("o"));
        assert_eq!(key("\u{a1}", Code::Digit1, Location::Standard, M::ALT | M::CONTROL).as_deref(), Some("1"));
        assert_eq!(key("\u{2264}", Code::Comma, Location::Standard, M::ALT).as_deref(), Some(","));
        assert_eq!(key("\u{1a}", Code::KeyZ, Location::Standard, M::CONTROL).as_deref(), Some("z"));
        // A key without a name by position keeps its character.
        assert_eq!(key("\u{2013}", Code::Minus, Location::Standard, M::ALT).as_deref(), Some("\u{2013}"));
        // The keypad's digits are not the page keys.
        assert_eq!(key("1", Code::Numpad1, Location::Numpad, M::empty()), None);
        assert_eq!(key("1", Code::Digit1, Location::Standard, M::empty()).as_deref(), Some("1"));
    }

    /// The host's VST3 keys become the window's key events: characters
    /// (Ctrl+letter also as its control code), editing keys, modifiers.
    #[test]
    fn host_keys_become_key_events() {
        use crate::hostkeys::{HostKey, modifier, vk};
        use keyboard_types::{Code, Key, KeyState, Modifiers as M};
        let ev = |character: u16, key_code, modifiers| host_keyboard_event(HostKey { down: true, character, key_code, modifiers });
        let a = ev('A' as u16, 0, modifier::SHIFT).unwrap();
        assert_eq!((a.key, a.code, a.modifiers, a.state), (Key::Character("A".into()), Code::KeyA, M::SHIFT, KeyState::Down));
        let cmd = if cfg!(target_os = "macos") { M::META } else { M::CONTROL };
        let c = ev(3, 0, modifier::COMMAND).unwrap();
        assert_eq!((c.key, c.code, c.modifiers), (Key::Character("c".into()), Code::KeyC, cmd));
        assert_eq!(ev('7' as u16, 0, 0).unwrap().code, Code::Digit7);
        assert_eq!(ev('\u{e9}' as u16, 0, 0).unwrap().key, Key::Character("\u{e9}".into()));
        assert_eq!(ev(0, vk::BACK, 0).unwrap().key, Key::Backspace);
        assert_eq!(ev(0, vk::RETURN, 0).unwrap().key, Key::Enter);
        assert_eq!(ev(0, vk::ENTER, 0).unwrap().key, Key::Enter);
        assert_eq!(ev(0, vk::LEFT, modifier::SHIFT).unwrap().modifiers, M::SHIFT);
        assert_eq!(ev(' ' as u16, vk::SPACE, 0).unwrap().key, Key::Character(" ".into()));
        // A modifier key alone, or a key without a character, is no event.
        assert!(ev(0, 50, modifier::SHIFT).is_none());
        assert!(ev(0x7f, 0, 0).is_none());
    }

    /// Cheap frames are drawn every display frame; costly ones are spaced
    /// to a quarter of a core, no slower than ten a second.
    #[test]
    fn costly_frames_are_spaced() {
        assert_eq!(pace(Duration::ZERO), Duration::ZERO);
        assert_eq!(pace(Duration::from_millis(4)), Duration::ZERO);
        assert_eq!(pace(Duration::from_millis(8)), Duration::from_millis(32));
        assert_eq!(pace(Duration::from_millis(20)), Duration::from_millis(80));
        assert_eq!(pace(Duration::from_millis(60)), SLOWEST_FRAME);
    }

    /// Frames during a sizer drag follow the pointer while they are cheap;
    /// costly ones are spaced to half a core, no slower than ten a second.
    #[test]
    fn costly_resize_frames_are_spaced() {
        assert_eq!(resize_pace(Duration::ZERO), Duration::ZERO);
        assert_eq!(resize_pace(Duration::from_millis(8)), Duration::ZERO);
        assert_eq!(resize_pace(Duration::from_millis(15)), Duration::from_millis(30));
        assert_eq!(resize_pace(Duration::from_millis(33)), Duration::from_millis(66));
        assert_eq!(resize_pace(Duration::from_millis(80)), SLOWEST_FRAME);
    }
}
