//! Engine-gated `deno_core` extension for `rt-ui` (compiled only with
//! `--features engine`).
//!
//! Every `op_ui_*` handler here is a thin `#[op2]` wrapper over this crate's
//! pure-Rust API: [`crate::ssr::render_to_string`] for `op_ui_ssr` and the
//! runtime↔UI [`channel`](crate::channel) for the webview ops. No UI logic lives
//! here; the crate stays engine-free and fully tested with the feature off.
//!
//! # The webview without WebKitGTK
//!
//! The WebKitGTK host lives behind the separate `webview` cargo feature and
//! needs libgtk-3 + WebKitGTK installed. When that feature is **off** (the
//! default, and what `rt-cli` builds) there is no UI thread to consume commands,
//! so the webview ops are a faithful shell: they open an id, queue the command
//! over the channel, and drain events — which are simply always empty because
//! nothing is producing them. Nothing is faked; the channel is real and a host
//! that later attaches to the runtime's command receiver would see the queued
//! commands. `op_ui_pack` is likewise not implemented at runtime — packaging is a
//! build-time concern, handled by the binary's embedded-asset build.

use std::io;

use deno_core::serde_json::Value;
use deno_core::{op2, Extension, OpState};

use crate::channel::{channel, UiCommand, UiCommands, UiEvent, UiEvents, UiHandle, WindowOptions};
use crate::ssr::{render_to_string, VNode};

/// Wire form of [`WindowOptions`], so `channel.rs` stays free of `deno_core`.
#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
struct OpenOptions {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    width: Option<i32>,
    #[serde(default)]
    height: Option<i32>,
    #[serde(default)]
    url: Option<String>,
}

impl OpenOptions {
    fn into_window_options(self) -> WindowOptions {
        let default = WindowOptions::default();
        WindowOptions {
            title: self.title.unwrap_or(default.title),
            width: self.width.unwrap_or(default.width),
            height: self.height.unwrap_or(default.height),
            url: self.url,
        }
    }
}

/// The `op_ui_*` state put into the runtime's [`OpState`]: the runtime end of the
/// runtime↔UI channel, plus the set of open window ids.
struct UiRuntime {
    /// Send commands to the UI thread.
    handle: UiHandle,
    /// The UI thread's command receiver. Held only so the channel stays open on
    /// the runtime side; a WebKitGTK host would adopt it (see [`extension`]).
    #[allow(dead_code, reason = "held to keep the command channel open")]
    commands: UiCommands,
    /// The runtime end of the UI event stream.
    events: UiEvents,
    next_id: u32,
}

impl UiRuntime {
    fn new() -> Self {
        let crate::channel::UiChannel {
            handle,
            commands,
            events,
            events_tx: _events_tx,
        } = channel();
        Self {
            handle,
            commands,
            events,
            next_id: 1,
        }
    }

    fn alloc(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn send(&self, command: UiCommand) -> Result<(), io::Error> {
        self.handle
            .send(command)
            .map_err(|_| io::Error::other("rt:ui: the UI is gone or its queue is full"))
    }
}

/// A JS value crossing the op boundary.
///
/// `deno_ops` rejects `serde_json::Value` as an op type (it is ambiguous with
/// `v8::Value`), so the bridge uses this plain serde newtype instead.
#[derive(Clone, Debug, deno_core::serde::Serialize, deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub struct JsValue(pub Value);

/// Convert one UI event to the JS shape `rt:ui` reads.
fn event_to_value(event: UiEvent) -> JsValue {
    let value = match event {
        UiEvent::Ready { id } => deno_core::serde_json::json!({ "type": "ready", "id": id }),
        UiEvent::Loaded { id } => deno_core::serde_json::json!({ "type": "loaded", "id": id }),
        UiEvent::TitleChanged { id, title } => {
            deno_core::serde_json::json!({ "type": "title", "id": id, "title": title })
        }
        UiEvent::Message { id, data } => {
            deno_core::serde_json::json!({ "type": "message", "id": id, "data": data })
        }
        UiEvent::Error { id, message } => {
            deno_core::serde_json::json!({ "type": "error", "id": id, "message": message })
        }
        UiEvent::Closed { id } => deno_core::serde_json::json!({ "type": "closed", "id": id }),
    };
    JsValue(value)
}

/// `op_ui_ssr` — render a vnode tree (the Rust `VNode` shape) to an HTML string.
#[op2]
#[serde]
fn op_ui_ssr(#[serde] node: VNode) -> JsValue {
    JsValue(Value::String(render_to_string(&node)))
}

/// `op_ui_webview_open` — open a webview window; returns its runtime-side id.
#[op2]
#[serde]
fn op_ui_webview_open(
    state: &mut OpState,
    #[serde] options: OpenOptions,
) -> Result<JsValue, io::Error> {
    let ui = state.borrow_mut::<UiRuntime>();
    let window = options.into_window_options();
    let id = ui.alloc();
    ui.send(UiCommand::Open {
        id,
        options: window,
    })?;
    Ok(JsValue(Value::from(id)))
}

/// `op_ui_webview_load_html` — load an HTML document string into a webview.
#[op2(fast)]
fn op_ui_webview_load_html(
    state: &mut OpState,
    id: u32,
    #[string] html: String,
) -> Result<(), io::Error> {
    state
        .borrow::<UiRuntime>()
        .send(UiCommand::LoadHtml { id, html })
}

/// `op_ui_webview_eval` — evaluate JavaScript in a webview.
#[op2(fast)]
fn op_ui_webview_eval(
    state: &mut OpState,
    id: u32,
    #[string] source: String,
) -> Result<(), io::Error> {
    state
        .borrow::<UiRuntime>()
        .send(UiCommand::Eval { id, source })
}

/// `op_ui_webview_title` — set a webview window's title.
#[op2(fast)]
fn op_ui_webview_title(
    state: &mut OpState,
    id: u32,
    #[string] title: String,
) -> Result<(), io::Error> {
    state
        .borrow::<UiRuntime>()
        .send(UiCommand::SetTitle { id, title })
}

/// `op_ui_webview_close` — close a webview window.
#[op2(fast)]
fn op_ui_webview_close(state: &mut OpState, id: u32) -> Result<(), io::Error> {
    state.borrow::<UiRuntime>().send(UiCommand::Close { id })
}

/// `op_ui_webview_events` — drain the UI→runtime events for a webview, as one
/// batch per tick (contracts.md §4).
#[op2]
#[serde]
fn op_ui_webview_events(state: &mut OpState, id: u32) -> Vec<JsValue> {
    let _ = id;
    let ui = state.borrow::<UiRuntime>();
    ui.events.drain().into_iter().map(event_to_value).collect()
}

/// `op_ui_pack` — package an entry module into a self-contained executable.
///
/// Packaging is a **build-time** concern in jsrex: the binary embeds `js/rt/**`
/// and `vendor/**` (see `rt-cli`'s build script), so there is nothing to write at
/// runtime. Rather than fake success, this reports that honestly.
#[op2(fast)]
fn op_ui_pack(#[string] entry: String) -> Result<(), io::Error> {
    Err(io::Error::other(format!(
        "rt:ui: op_ui_pack is not supported at runtime (entry {entry}); \
         packaging happens at build time — build a release binary with embedded assets"
    )))
}

deno_core::extension!(
    jsrex_ui,
    ops = [
        op_ui_ssr,
        op_ui_webview_open,
        op_ui_webview_load_html,
        op_ui_webview_eval,
        op_ui_webview_title,
        op_ui_webview_close,
        op_ui_webview_events,
        op_ui_pack,
    ],
    state = |state| {
        state.put(UiRuntime::new());
    },
);

/// Build the `rt-ui` extension.
pub fn extension() -> Extension {
    jsrex_ui::init()
}

/// The extension's registered name (as seen by `deno_core`).
pub const EXTENSION_NAME: &str = "jsrex_ui";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_options_fill_in_defaults() {
        let options = OpenOptions {
            title: None,
            width: None,
            height: None,
            url: Some("https://example.com".to_string()),
        }
        .into_window_options();
        let default = WindowOptions::default();
        assert_eq!(options.title, default.title);
        assert_eq!(options.width, default.width);
        assert_eq!(options.url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn events_serialize_to_tagged_values() {
        assert_eq!(
            event_to_value(UiEvent::Message {
                id: 4,
                data: "hi".into()
            })
            .0,
            deno_core::serde_json::json!({ "type": "message", "id": 4, "data": "hi" })
        );
        assert_eq!(
            event_to_value(UiEvent::Ready { id: 4 }).0,
            deno_core::serde_json::json!({ "type": "ready", "id": 4 })
        );
    }
}
