//! Ghostty's terminal engine, libghostty-vt, behind a small safe API. It parses output and keeps
//! the screen; it draws nothing, starts nothing and reads no settings. Output is untrusted: see
//! `limits` and `untrusted` for what a program running in the terminal cannot do.
#![cfg(target_os = "macos")]
#![warn(clippy::undocumented_unsafe_blocks)]

#[allow(dead_code, non_camel_case_types, non_upper_case_globals)]
#[allow(clippy::all, clippy::undocumented_unsafe_blocks)]
#[rustfmt::skip]
mod bindings;
mod input;
mod limits;
mod links;
mod paste;
mod render;
mod selection;
mod terminal;
mod untrusted;

pub use input::{Key, KeyAction, KeyInput, Modifiers, MouseAction, MouseButton, MouseInput};
pub use limits::{COLUMNS, MEMORY_CEILING, REPLY_BYTES, ROWS, SCROLLBACK_BYTES};
pub use paste::Pasted;
pub use render::{Attributes, Cell, Cursor, CursorShape, Damage, Row, Screen, Underline, Width};
pub use selection::Autoscroll;
pub use terminal::{Rgb, Scroll, Scrollbar, Size, Terminal, Theme};
pub use untrusted::{title, web_link};

use bindings as ffi;

/// Why libghostty-vt could not do something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    OutOfMemory,
    /// The library refused a call, which for a fixed call from this crate is a bug in it.
    Refused(i32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::OutOfMemory => formatter.write_str("the terminal engine ran out of memory"),
            Error::Refused(code) => {
                write!(formatter, "the terminal engine refused a call ({code})")
            }
        }
    }
}

impl std::error::Error for Error {}

fn check(result: ffi::GhosttyResult) -> Result<(), Error> {
    match result {
        ffi::GHOSTTY_SUCCESS => Ok(()),
        ffi::GHOSTTY_OUT_OF_MEMORY => Err(Error::OutOfMemory),
        other => Err(Error::Refused(other)),
    }
}

/// The library version, which a test compares with the pinned one.
pub fn version() -> &'static str {
    // SAFETY: the function takes nothing and returns a static NUL-terminated string.
    let version = unsafe { std::ffi::CStr::from_ptr(ffi::ghostty_version().cast()) };
    version.to_str().unwrap_or_default()
}
