//! The `rt:ui/webview` op table and its GTK host thread.
//!
//! The webview state is thread-local: each runtime thread owns its engine and
//! therefore its own GTK host. One host serves every window; commands carry a
//! window id and events are queued per id, so a tick drains only the window it
//! asked about.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};
use rt_ui::{channel, UiChannel, UiCommand, UiEvent, UiEvents, UiHandle, WindowOptions};

const BUILD_ID: &str = env!("JREX_BUILD_ID");
const UI_THREAD: &str = "gtk-main";
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_ERROR: &str = "rt:ui/webview: the UI is gone or its queue is full";
const NO_WINDOW: &str = "rt:ui/webview: the GTK host is not running";

thread_local! {
    static UI: RefCell<Option<WebviewState>> = const { RefCell::new(None) };
}

struct WebviewState {
    handle: UiHandle,
    events: UiEvents,
    next_id: u32,
    pending: HashMap<u32, Vec<UiEvent>>,
}

#[derive(Deserialize)]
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

unsafe extern "C" fn available(_args: *const Arg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    out.boolean(display_available());
}

unsafe extern "C" fn open(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, open_window(args.json(0)));
}

unsafe extern "C" fn load_html(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        send(UiCommand::LoadHtml {
            id: args.u32(0),
            html: args.str(1).to_owned(),
        }),
    );
}

unsafe extern "C" fn eval(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        send(UiCommand::Eval {
            id: args.u32(0),
            source: args.str(1).to_owned(),
        }),
    );
}

unsafe extern "C" fn title(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        send(UiCommand::SetTitle {
            id: args.u32(0),
            title: args.str(1).to_owned(),
        }),
    );
}

unsafe extern "C" fn close(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, send(UiCommand::Close { id: args.u32(0) }));
}

unsafe extern "C" fn events(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    json_out(&mut out, drain(args.u32(0)));
}

fn open_window(json: &str) -> Result<u32, String> {
    let options = parse_options(json)?;
    if !display_available() {
        return Err("rt:ui/webview: no DISPLAY or WAYLAND_DISPLAY to open a window".to_owned());
    }
    ensure_started()?;
    UI.with(|cell| {
        let mut slot = cell.borrow_mut();
        let state = slot.as_mut().ok_or_else(|| NO_WINDOW.to_owned())?;
        let id = state.next_id;
        state.next_id = state.next_id.wrapping_add(1).max(1);
        state
            .handle
            .send(UiCommand::Open { id, options })
            .map_err(|_| SEND_ERROR.to_owned())?;
        Ok(id)
    })
}

fn ensure_started() -> Result<(), String> {
    if UI.with(|cell| cell.borrow().is_some()) {
        return Ok(());
    }
    let UiChannel {
        handle,
        commands,
        events,
        events_tx,
    } = channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name(UI_THREAD.to_owned())
        .spawn(move || {
            let on_ready = move |result| {
                let _ = ready_tx.send(result);
            };
            if let Err(error) = rt_ui::webview::run(commands, events_tx, on_ready) {
                eprintln!("rt:ui/webview: {error}");
            }
        })
        .map_err(|error| format!("rt:ui/webview: cannot start the GTK thread: {error}"))?;
    let ready = ready_rx
        .recv_timeout(READY_TIMEOUT)
        .map_err(|_| "rt:ui/webview: the GTK thread did not start".to_owned())?;
    ready?;
    UI.with(|cell| {
        *cell.borrow_mut() = Some(WebviewState {
            handle,
            events,
            next_id: 1,
            pending: HashMap::new(),
        });
    });
    Ok(())
}

fn send(command: UiCommand) -> Result<(), String> {
    let handle = with_state(|state| state.handle.clone())?;
    handle.send(command).map_err(|_| SEND_ERROR.to_owned())
}

fn drain(id: u32) -> Result<String, String> {
    let events = UI.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(state) = slot.as_mut() else {
            return Vec::new();
        };
        let mut mine = state.pending.remove(&id).unwrap_or_default();
        for event in state.events.drain() {
            if event.id() == id {
                mine.push(event);
            } else {
                state.pending.entry(event.id()).or_default().push(event);
            }
        }
        mine
    });
    let values: Vec<Value> = events.into_iter().map(event_to_value).collect();
    serde_json::to_string(&values).map_err(|error| error.to_string())
}

fn event_to_value(event: UiEvent) -> Value {
    match event {
        UiEvent::Ready { id } => json!({ "type": "ready", "id": id }),
        UiEvent::Loaded { id } => json!({ "type": "loaded", "id": id }),
        UiEvent::TitleChanged { id, title } => json!({ "type": "title", "id": id, "title": title }),
        UiEvent::Message { id, data } => json!({ "type": "message", "id": id, "data": data }),
        UiEvent::Error { id, message } => json!({ "type": "error", "id": id, "message": message }),
        UiEvent::Closed { id } => json!({ "type": "closed", "id": id }),
    }
}

fn with_state<T>(body: impl FnOnce(&WebviewState) -> T) -> Result<T, String> {
    UI.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(body)
            .ok_or_else(|| NO_WINDOW.to_owned())
    })
}

fn parse_options(json: &str) -> Result<WindowOptions, String> {
    let options: OpenOptions = serde_json::from_str(json).map_err(|error| error.to_string())?;
    Ok(options.into_window_options())
}

fn display_available() -> bool {
    let display = std::env::var_os("DISPLAY").is_some();
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    display || wayland
}

fn number(out: &mut Ret, result: Result<u32, String>) {
    match result {
        Ok(value) => out.u32(value),
        Err(error) => out.error(&error),
    }
}

fn unit(out: &mut Ret, result: Result<(), String>) {
    match result {
        Ok(()) => out.unit(),
        Err(error) => out.error(&error),
    }
}

fn json_out(out: &mut Ret, result: Result<String, String>) {
    match result {
        Ok(value) => out.json(&value),
        Err(error) => out.error(&error),
    }
}

static OPS: [OpDesc; 7] = [
    OpDesc::slow(Bytes::from_slice(b"op_ui_webview_available"), available),
    OpDesc::slow(Bytes::from_slice(b"op_ui_webview_open"), open),
    OpDesc::slow(Bytes::from_slice(b"op_ui_webview_load_html"), load_html),
    OpDesc::slow(Bytes::from_slice(b"op_ui_webview_eval"), eval),
    OpDesc::slow(Bytes::from_slice(b"op_ui_webview_title"), title),
    OpDesc::slow(Bytes::from_slice(b"op_ui_webview_close"), close),
    OpDesc::slow(Bytes::from_slice(b"op_ui_webview_events"), events),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:ui/webview"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_become_page_events() {
        let value = event_to_value(UiEvent::Message {
            id: 3,
            data: "{\"type\":\"click\",\"id\":3}".to_owned(),
        });
        assert_eq!(value["type"], "message");
        assert_eq!(value["id"], 3);
        assert_eq!(value["data"], "{\"type\":\"click\",\"id\":3}");
    }

    #[test]
    fn operations_need_a_running_host() {
        assert!(with_state(|_| ()).is_err());
    }

    #[test]
    fn every_window_drains_only_its_own_events() {
        let UiChannel {
            handle,
            commands: _commands,
            events,
            events_tx,
        } = channel();
        events_tx.send(UiEvent::Ready { id: 1 });
        events_tx.send(UiEvent::Ready { id: 2 });
        events_tx.send(UiEvent::Message {
            id: 1,
            data: "hi".to_owned(),
        });
        UI.with(|cell| {
            *cell.borrow_mut() = Some(WebviewState {
                handle,
                events,
                next_id: 3,
                pending: HashMap::new(),
            });
        });

        let two = drain(2).expect("drain 2");
        assert!(two.contains("\"id\":2"), "{two}");
        assert!(!two.contains("\"id\":1"), "{two}");

        let one = drain(1).expect("drain 1");
        assert!(one.contains("\"type\":\"ready\""), "{one}");
        assert!(one.contains("\"type\":\"message\""), "{one}");
        assert!(!one.contains("\"id\":2"), "{one}");

        assert_eq!(drain(3).expect("drain 3"), "[]");
        UI.with(|cell| *cell.borrow_mut() = None);
    }
}
