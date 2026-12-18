#![allow(unexpected_cfgs)]
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod win;
#[cfg(target_os = "linux")]
mod x11;

mod clipboard;
mod event;
mod keyboard;
mod mouse_cursor;
mod window;
mod window_info;
mod window_open_options;

#[cfg(feature = "opengl")]
pub mod gl;

pub use clipboard::*;
pub use event::*;
pub use mouse_cursor::MouseCursor;
#[cfg(target_os = "windows")]
pub use win::ImageCursor;
pub use window::*;
pub use window_info::*;
pub use window_open_options::*;

#[cfg(target_os = "macos")]
pub use macos::{background_gui, BACKGROUND_GUI_ENV};
#[cfg(target_os = "linux")]
pub use x11::{background_gui, BACKGROUND_GUI_ENV};
