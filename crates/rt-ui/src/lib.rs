//! Track J — UI and packaging.
//!
//! Preact is vendored as the diff engine and nothing more. Templates are plain
//! tagged strings (`html`, i.e. htm) or `.jsx` (transformed inside the runtime's
//! loader — ADR-0003); either way there is no external build step.
//! `preact-render-to-string` gives us SSR; the WebKitGTK webview gives us the
//! desktop path. The webview host ships as its own `rt:ui/webview` module, so a
//! runtime that only needs SSR never links GTK.
//!
//! The GTK loop owns whichever thread starts it. The JS runtime runs on its own
//! thread and talks to the UI over a channel, so this crate never calls into the
//! runtime synchronously. [`UI_THREAD`] names the GTK thread; [`RUNTIME_THREAD`]
//! names the runtime's.
//!
//! # Layout
//!
//! * [`ssr`] — the server-side rendering bridge: a pure-Rust vnode model and
//!   [`render_to_string`], the native counterpart of the JS `render()`.
//! * [`channel`] — the runtime↔UI channel: commands flow runtime→UI, events
//!   flow UI→runtime and are drained in one batch per tick (CONTRACTS §4).
//! * `webview` — the WebKitGTK host, behind the `webview` cargo feature (**off**
//!   by default, so the default build has no GTK system dependency).
//!
//! This crate is engine-free: it never depends on `deno_core`, so the default
//! build stays fast. Ops are registered by `rt-core`, which composes this
//! crate's surface; [`ops`] owns the `op_ui_*` names.

pub mod channel;
#[cfg(feature = "plugin")]
pub mod plugin;
pub mod ssr;

/// The `deno_core` extension that bridges the `op_ui_*` ops to this crate's
/// pure-Rust SSR/UI API. Compiled only with `--features engine`; the default
/// build never touches `deno_core`.
#[cfg(feature = "engine-core")]
pub mod engine;

#[cfg(feature = "webview")]
pub mod webview;

pub use channel::{
    channel, UiChannel, UiCommand, UiCommands, UiEvent, UiEventSender, UiEvents, UiHandle,
    WindowOptions,
};
#[cfg(feature = "engine-core")]
pub use engine::extension as ui_extension;
pub use ssr::{escape_attr, escape_text, render_to_string, AttrValue, Element, VNode};

/// The thread the GTK UI must run on.
pub const UI_THREAD: &str = "gtk-main";
/// The thread the JS runtime runs on (separate from [`UI_THREAD`]).
pub const RUNTIME_THREAD: &str = "js-runtime";

/// Op names owned by this crate (see `contracts.md` §2). Kept in sync with
/// `OP` in `js/rt/ui.js`.
pub mod ops {
    /// Native SSR bridge: render a vnode tree to an HTML string (the native
    /// counterpart of the JS `render()`, which uses the vendored
    /// `preact-render-to-string`).
    pub const OP_SSR: &str = "op_ui_ssr";
    /// Package an entry module into a single self-contained executable.
    pub const OP_PACK: &str = "op_ui_pack";

    /// Every op this crate owns, in freeze order. The webview ops belong to the
    /// separate `rt:ui/webview` module.
    pub const ALL: &[&str] = &[OP_SSR, OP_PACK];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_and_runtime_are_on_different_threads() {
        assert_ne!(UI_THREAD, RUNTIME_THREAD);
    }

    #[test]
    fn op_names_are_namespaced_and_unique() {
        for op in ops::ALL {
            assert!(op.starts_with("op_ui_"), "bad prefix: {op}");
        }
        let mut seen = ops::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");
        assert_eq!(ops::OP_SSR, "op_ui_ssr");
        assert_eq!(ops::OP_PACK, "op_ui_pack");
    }
}
