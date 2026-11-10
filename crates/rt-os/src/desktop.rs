//! Track F — the desktop-integration surface behind `rt:desktop`.
//!
//! Four one-shot, user-initiated actions for a trusted Linux runtime:
//!
//! * [`read_text`] / [`write_text`] — the clipboard (X11 via `arboard`).
//! * [`open`] — open a URL or file (XDG portal `OpenURI`, fallback `xdg-open`).
//! * [`notify`] — a desktop notification (portal `Notification.AddNotification`,
//!   fallback `org.freedesktop.Notifications.Notify`).
//!
//! The D-Bus calls go through [`dbus`], the crate's own minimal client — see
//! that module for why.
//!
//! Everything here is a plain-Rust API: the `op_os_*` wrappers live in
//! `rt-core`, per `AGENTS.md` §1 (only `rt-core` registers ops). No function
//! here wakes JS one event at a time; these are promises, not signals — a
//! clipboard read or an "open" happens once and returns.
//!
//! # Failure is a value, never a panic
//!
//! A headless machine has no X display and no session bus. Every path surfaces
//! that as an [`io::Error`]: `arboard` cannot open a display, the D-Bus client
//! cannot reach `$DBUS_SESSION_BUS_ADDRESS`. Callers (and tests) treat the error
//! as "desktop integration unavailable here", never a crash.
//!
//! # Why these dependencies
//!
//! * **Clipboard — `arboard`**: ~2.7k lines, and with `default-features = false`
//!   it drops the `image` bundle, leaving a shallow tree (`x11rb`, `parking_lot`,
//!   `percent-encoding`, `log`). Shelling out to `wl-copy`/`xclip` would add no
//!   crate but would require those binaries and behave differently per display
//!   server. The crate is the smaller, more portable choice.
//! * **D-Bus — none**: [`crate::dbus`] speaks the wire protocol directly over
//!   a Unix socket. `zbus` cost 67 crates and `rustbus` 16 for three one-shot
//!   calls; the protocol subset the portals need is small and frozen.

use std::io;

#[cfg(feature = "desktop")]
mod clipboard;
#[cfg(feature = "desktop")]
mod portal;
mod uri;

#[cfg(feature = "desktop")]
pub use portal::notification_fields;
pub use uri::to_uri;

/// Read the clipboard's current text.
#[cfg(feature = "desktop")]
pub fn read_text() -> io::Result<String> {
    clipboard::read()
}

/// Read the clipboard's current text.
///
/// Without the `desktop` profile there is no clipboard backend, so this is a
/// clean `Unsupported` value rather than a missing op.
#[cfg(not(feature = "desktop"))]
pub fn read_text() -> io::Result<String> {
    Err(unsupported("clipboard read"))
}

/// Replace the clipboard's text.
#[cfg(feature = "desktop")]
pub fn write_text(text: &str) -> io::Result<()> {
    clipboard::write(text)
}

/// Replace the clipboard's text.
#[cfg(not(feature = "desktop"))]
pub fn write_text(_text: &str) -> io::Result<()> {
    Err(unsupported("clipboard write"))
}

/// Open a URL or local path, preferring the XDG portal and falling back to
/// `xdg-open`.
#[cfg(feature = "desktop")]
pub fn open(target: &str) -> io::Result<()> {
    portal::open(target)
}

/// Open a URL or local path. Requires the `desktop` profile.
#[cfg(not(feature = "desktop"))]
pub fn open(_target: &str) -> io::Result<()> {
    Err(unsupported("open"))
}

/// Send a desktop notification. There is no way to learn whether it was shown
/// (the portal says so explicitly); `Ok(())` means it was handed off.
#[cfg(feature = "desktop")]
pub fn notify(title: &str, body: &str) -> io::Result<()> {
    portal::notify(title, body)
}

/// Send a desktop notification. Requires the `desktop` profile.
#[cfg(not(feature = "desktop"))]
pub fn notify(_title: &str, _body: &str) -> io::Result<()> {
    Err(unsupported("notify"))
}

#[cfg(not(feature = "desktop"))]
fn unsupported(action: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("rt:desktop: {action} needs the desktop build profile"),
    )
}
