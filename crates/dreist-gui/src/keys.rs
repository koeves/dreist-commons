//! A pressed key as the window hands it to the [`App`]: the window and the
//! UI checks ([`crate::uicheck`]) share this path.

use crate::app::{App, UiEvent};

/// A key going down.
#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    /// A key that types `text`; `shortcut` is its shortcut name (the
    /// window's `shortcut_key`: the lower-case letter by position, `None`
    /// for keys no shortcut uses).
    Char { text: String, shortcut: Option<String> },
    /// A key without text: "Enter", "Escape", "Backspace", "Delete",
    /// "Left", "Right", "Up", "Down", "Home", "End", "Tab", or "" for any
    /// other.
    Named(&'static str),
}

impl Key {
    /// A typed character whose shortcut name is itself, lower case.
    pub fn char(c: &str) -> Key {
        Key::Char { text: c.into(), shortcut: Some(c.to_lowercase()) }
    }
}

/// What became of a key.
#[derive(Clone, Debug, PartialEq)]
pub enum Keyed {
    /// The editor used it.
    Used,
    /// The editor did not use it but keeps it from the host.
    Captured,
    /// The key goes on to the host.
    Ignored,
    /// An editing shortcut (cut, copy, paste, select all, undo, redo) for
    /// the text box being edited, by shortcut name; the key is captured.
    Edit(Option<String>),
}

/// What keys go to: the app and the owner its events go to.
pub trait Target {
    fn app(&mut self) -> &mut App;
    fn event(&mut self, ev: &UiEvent);
}

fn dispatch(t: &mut impl Target, events: Vec<UiEvent>) {
    for e in &events {
        t.event(e);
    }
}

/// Hand a key going down to `t`'s app; the events it makes go to `t` in
/// order. `captures` keeps unused keys from the host (a standalone app).
pub fn key_down(t: &mut impl Target, key: &Key, captures: bool) -> Keyed {
    let editing = t.app().is_editing();
    let pass = if captures { Keyed::Captured } else { Keyed::Ignored };
    match key {
        Key::Char { text, shortcut } => {
            let cmd = t.app().mods.cmd;
            // [re:f26c4b]: a text box being edited takes the editing
            // shortcuts and lets no other one through.
            if cmd && editing {
                return Keyed::Edit(shortcut.clone());
            }
            if cmd || !editing {
                let Some(key) = shortcut else { return pass };
                let ev = t.app().shortcut(key);
                if ev.is_empty() {
                    return pass;
                }
                dispatch(t, ev);
                return if cmd || captures { Keyed::Captured } else { Keyed::Ignored };
            }
            if !t.app().key_text(text) {
                return Keyed::Ignored;
            }
            Keyed::Used
        }
        Key::Named("Escape") if t.app().escape() => Keyed::Used,
        Key::Named(name) if !editing => {
            let key = match *name {
                // In a list Backspace goes back instead of deleting.
                "Backspace" if t.app().list_keys() => "backspace",
                "Backspace" | "Delete" => "delete",
                "Left" => "left",
                "Right" => "right",
                "Up" => "up",
                "Down" => "down",
                "Enter" => "enter",
                _ => return pass,
            };
            let ev = t.app().shortcut(key);
            dispatch(t, ev);
            Keyed::Used
        }
        Key::Named(name) => {
            let name = if matches!(*name, "Up" | "Down") { "" } else { name };
            let (ev, used) = t.app().key_named(name);
            dispatch(t, ev);
            if used { Keyed::Used } else { Keyed::Ignored }
        }
    }
}
