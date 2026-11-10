//! The optional `rt:gpui` module: a native window manager and declarative scene
//! renderer built on GPUI.
//!
//! The crate is engine-free and ships as a `cdylib` behind the shared plugin
//! ABI. Its UI lives on a thread it owns; the runtime posts commands and drains
//! events, so nothing here touches V8.
//!
//! # Layout
//!
//! * [`scene`] — the serde shapes and the `#rrggbb` colour parser.
//! * [`render`] — scene nodes to GPUI elements.
//! * [`app`] — the UI thread, command channel, and event queue.
//! * [`plugin`] — the exported op table.

pub mod app;
pub mod plugin;
pub mod render;
pub mod scene;
mod ui;

pub use app::{Event, UI_THREAD};
pub use scene::{parse_color, parse_scene, parse_window_options, Scene, WindowOptions};
