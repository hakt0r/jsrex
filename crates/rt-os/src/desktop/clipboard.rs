//! The clipboard, via `arboard`.
//!
//! `arboard` connects to the display itself; on a headless machine that fails
//! and the error is returned as a value.

use std::io;

use arboard::Clipboard;

/// Read the clipboard's text.
pub fn read() -> io::Result<String> {
    open()?.get_text().map_err(to_io)
}

/// Replace the clipboard's text.
pub fn write(text: &str) -> io::Result<()> {
    open()?.set_text(text.to_string()).map_err(to_io)
}

fn open() -> io::Result<Clipboard> {
    Clipboard::new().map_err(to_io)
}

fn to_io(error: arboard::Error) -> io::Error {
    io::Error::other(format!("rt:desktop: clipboard: {error}"))
}
