//! The `rt:ui/webview` module: a WebKitGTK window host behind the shared widget
//! API.
//!
//! GTK runs on a thread this module owns, exactly like `rt:gpui`; the runtime
//! posts commands and drains events once per tick. Building this crate links
//! GTK and WebKitGTK, which is why it is a module of its own.

pub mod plugin;
