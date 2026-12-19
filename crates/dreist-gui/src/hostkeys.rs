//! Keys a plugin host hands the editor itself instead of its window (VST3
//! `IPlugView::onKeyDown`): Live on Windows types into a plugin's text boxes
//! only this way. The host calls in on its UI thread; the window takes the
//! keys on its next frame.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// One key from the host, in VST3 terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostKey {
    pub down: bool,
    /// The UTF-16 character, or 0 for a virtual key.
    pub character: u16,
    /// The VST3 virtual key code (`KEY_*`, see [`vk`]), or 0.
    pub key_code: i16,
    /// The VST3 modifier bits (see [`modifier`]).
    pub modifiers: i16,
}

/// VST3 virtual key codes (`VirtualKeyCodes`).
pub mod vk {
    pub const BACK: i16 = 1;
    pub const TAB: i16 = 2;
    pub const RETURN: i16 = 4;
    pub const ESCAPE: i16 = 6;
    pub const SPACE: i16 = 7;
    pub const END: i16 = 9;
    pub const HOME: i16 = 10;
    pub const LEFT: i16 = 11;
    pub const UP: i16 = 12;
    pub const RIGHT: i16 = 13;
    pub const DOWN: i16 = 14;
    pub const ENTER: i16 = 19;
    pub const DELETE: i16 = 22;
}

/// VST3 key modifier bits (`KeyModifier`).
pub mod modifier {
    pub const SHIFT: i16 = 1 << 0;
    pub const ALT: i16 = 1 << 1;
    /// Ctrl off macOS, Command on macOS.
    pub const COMMAND: i16 = 1 << 2;
    /// Ctrl on macOS.
    pub const CONTROL: i16 = 1 << 3;
}

/// The keys the host passed and not yet taken, plus whether a text box is
/// being edited (the window updates it every frame).
#[derive(Debug, Default)]
pub struct HostKeys {
    editing: AtomicBool,
    list: AtomicBool,
    queue: Mutex<Vec<HostKey>>,
}

impl HostKeys {
    /// A key from the host's VST3 `onKeyDown` / `onKeyUp`: true when the
    /// editor takes it. Only while a text box is edited, or for the keys of
    /// a list in use ([`list_key`]), and only on Windows (elsewhere the hosts
    /// give the editor's window the keys), so the host keeps its own
    /// shortcuts.
    pub fn vst3(&self, down: bool, character: u16, key_code: i16, modifiers: i16) -> bool {
        if !cfg!(windows) || !self.wants(key_code, modifiers) {
            return false;
        }
        self.push(HostKey { down, character, key_code, modifiers });
        true
    }

    fn wants(&self, key_code: i16, modifiers: i16) -> bool {
        self.editing.load(Ordering::Relaxed) || (self.list.load(Ordering::Relaxed) && list_key(key_code, modifiers))
    }

    fn push(&self, key: HostKey) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).push(key);
    }

    /// Whether a text box is being edited (the window sets it each frame).
    pub fn set_editing(&self, editing: bool) {
        self.editing.store(editing, Ordering::Relaxed);
    }

    /// Whether a list has the keys ([`crate::app::App::list_keys`]; the
    /// window sets it each frame).
    pub fn set_list(&self, list: bool) {
        self.list.store(list, Ordering::Relaxed);
    }

    /// The keys passed since the last call, oldest first.
    pub fn take(&self) -> Vec<HostKey> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The keys that move through a list: the arrows, Return and Backspace,
/// with no modifier but Shift.
fn list_key(key_code: i16, modifiers: i16) -> bool {
    modifiers & !modifier::SHIFT == 0 && matches!(key_code, vk::UP | vk::DOWN | vk::LEFT | vk::RIGHT | vk::RETURN | vk::ENTER | vk::BACK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_in_use_takes_its_keys_only() {
        let keys = HostKeys::default();
        assert!(!keys.wants(vk::DOWN, 0));
        keys.set_list(true);
        for k in [vk::UP, vk::DOWN, vk::LEFT, vk::RIGHT, vk::RETURN, vk::BACK] {
            assert!(keys.wants(k, 0), "{k}");
        }
        assert!(keys.wants(vk::LEFT, modifier::SHIFT));
        assert!(!keys.wants(vk::SPACE, 0), "the host's transport key");
        assert!(!keys.wants(vk::DOWN, modifier::COMMAND));
        assert!(!keys.wants(0, 0), "typed characters");
        keys.set_list(false);
        assert!(!keys.wants(vk::DOWN, 0));
    }

    #[test]
    fn keys_pass_only_while_a_text_box_is_edited() {
        let keys = HostKeys::default();
        assert!(!keys.vst3(true, 'a' as u16, 0, 0));
        keys.set_editing(true);
        assert_eq!(keys.vst3(true, 'a' as u16, 0, 0), cfg!(windows));
        let taken = keys.take();
        assert_eq!(taken.len(), usize::from(cfg!(windows)));
        assert!(keys.take().is_empty());
    }
}
