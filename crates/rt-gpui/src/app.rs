//! The runtime→UI command channel, the UI→runtime event queue, and the global
//! handle that owns the UI thread.
//!
//! The UI thread itself lives in [`crate::ui`]. Here we only spawn it, allocate
//! window ids, post commands, and drain events; a dead UI becomes an error
//! string, never a panic.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::scene::{Scene, WindowOptions};
use crate::ui;

pub const UI_THREAD: &str = "gpui-ui";
const CHANNEL_BOUND: usize = 256;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const GONE: &str = "rt:gpui: the UI is gone";
const SEND_ERROR: &str = "rt:gpui: the UI is gone or its queue is full";
const START_ERROR: &str = "rt:gpui: GPUI could not start (is a display available?)";
const START_TIMEOUT: &str = "rt:gpui: the UI did not start in time";

#[derive(Debug, Clone)]
pub enum Command {
    Open { id: u32, options: WindowOptions },
    Render { id: u32, scene: Scene },
    Title { id: u32, title: String },
    Close { id: u32 },
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Click { id: u32 },
    Key {
        key: String,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    },
    Closed,
}

impl Event {
    pub fn key(key: String, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Self {
        Event::Key { key, ctrl, alt, shift, meta }
    }

    pub fn to_value(&self) -> serde_json::Value {
        match self {
            Event::Click { id } => serde_json::json!({ "type": "click", "id": id }),
            Event::Key { key, ctrl, alt, shift, meta } => serde_json::json!({
                "type": "key",
                "key": key,
                "ctrl": ctrl,
                "alt": alt,
                "shift": shift,
                "meta": meta,
            }),
            Event::Closed => serde_json::json!({ "type": "closed" }),
        }
    }
}

pub struct UiHandle {
    commands: SyncSender<Command>,
    next_id: u32,
    alive: Arc<AtomicBool>,
}

impl UiHandle {
    fn allocate(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn send(&self, command: Command) -> Result<(), String> {
        if !self.alive.load(Ordering::Relaxed) {
            return Err(GONE.to_owned());
        }
        self.commands
            .try_send(command)
            .map_err(|_| SEND_ERROR.to_owned())
    }
}

static UI: Mutex<Option<UiHandle>> = Mutex::new(None);
static EVENTS: Mutex<Vec<(u32, Event)>> = Mutex::new(Vec::new());

fn ui() -> MutexGuard<'static, Option<UiHandle>> {
    match UI.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    }
}

fn event_queue() -> MutexGuard<'static, Vec<(u32, Event)>> {
    match EVENTS.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    }
}

pub fn open(options: WindowOptions) -> Result<u32, String> {
    display_required()?;
    ensure_started()?;
    let mut guard = ui();
    let handle = guard.as_mut().ok_or_else(gone)?;
    let id = handle.allocate();
    handle.send(Command::Open { id, options })?;
    Ok(id)
}

pub fn render(id: u32, scene: Scene) -> Result<(), String> {
    send(Command::Render { id, scene })
}

pub fn title(id: u32, title: String) -> Result<(), String> {
    send(Command::Title { id, title })
}

pub fn close(id: u32) -> Result<(), String> {
    send(Command::Close { id })
}

pub fn quit() -> Result<(), String> {
    send(Command::Quit)
}

pub fn display_available() -> bool {
    let display = std::env::var_os("DISPLAY").is_some();
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    display || wayland
}

fn display_required() -> Result<(), String> {
    if display_available() {
        return Ok(());
    }
    Err("rt:gpui: no DISPLAY or WAYLAND_DISPLAY to open a native window".to_owned())
}

fn send(command: Command) -> Result<(), String> {
    match ui().as_ref() {
        Some(handle) => handle.send(command),
        None => Err(gone()),
    }
}

pub fn push_event(window: u32, event: Event) {
    event_queue().push((window, event));
}

pub fn drain_events(window: u32) -> Vec<Event> {
    let mut drained = Vec::new();
    event_queue().retain(|(id, event)| {
        if *id == window {
            drained.push(event.clone());
            false
        } else {
            true
        }
    });
    drained
}

fn ensure_started() -> Result<(), String> {
    let mut guard = ui();
    match guard.as_ref() {
        Some(handle) if handle.alive.load(Ordering::Relaxed) => return Ok(()),
        Some(_) => return Err(gone()),
        None => {}
    }
    let (commands, receiver) = mpsc::sync_channel(CHANNEL_BOUND);
    let (ready_tx, ready_rx) = mpsc::channel();
    let alive = Arc::new(AtomicBool::new(false));
    spawn_ui(receiver, ready_tx, alive.clone())?;
    match ready_rx.recv_timeout(STARTUP_TIMEOUT) {
        Ok(Ok(())) => {
            *guard = Some(UiHandle {
                commands,
                next_id: 1,
                alive,
            });
            Ok(())
        }
        Ok(Err(error)) => Err(error),
        Err(_) => Err(START_TIMEOUT.to_owned()),
    }
}

fn spawn_ui(
    receiver: Receiver<Command>,
    ready: Sender<Result<(), String>>,
    alive: Arc<AtomicBool>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name(UI_THREAD.to_owned())
        .spawn(move || ui::run_ui(receiver, ready, alive, START_ERROR))
        .map(|_| ())
        .map_err(|error| format!("rt:gpui: could not spawn the UI thread: {error}"))
}

fn gone() -> String {
    GONE.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_filtered_per_window() {
        push_event(1, Event::Click { id: 3 });
        push_event(2, Event::Closed);
        assert_eq!(drain_events(1), vec![Event::Click { id: 3 }]);
        assert!(drain_events(1).is_empty());
        assert_eq!(drain_events(2), vec![Event::Closed]);
    }

    #[test]
    fn event_values_match_the_wire_shape() {
        assert_eq!(
            Event::Click { id: 9 }.to_value(),
            serde_json::json!({ "type": "click", "id": 9 })
        );
        assert_eq!(
            Event::Closed.to_value(),
            serde_json::json!({ "type": "closed" })
        );
    }

    #[test]
    fn key_values_match_the_wire_shape() {
        assert_eq!(
            Event::key("enter".into(), false, false, false, false).to_value(),
            serde_json::json!({
                "type": "key",
                "key": "enter",
                "ctrl": false,
                "alt": false,
                "shift": false,
                "meta": false,
            })
        );
    }

    #[test]
    fn a_dead_ui_reports_an_error_instead_of_panicking() {
        let (commands, receiver) = mpsc::sync_channel(1);
        drop(receiver);
        let handle = UiHandle {
            commands,
            next_id: 1,
            alive: Arc::new(AtomicBool::new(true)),
        };
        let error = handle.send(Command::Quit).expect_err("dead ui");
        assert!(error.contains("gone"), "{error}");
    }

    #[test]
    fn an_exited_ui_refuses_new_commands() {
        let (commands, _receiver) = mpsc::sync_channel(1);
        let handle = UiHandle {
            commands,
            next_id: 1,
            alive: Arc::new(AtomicBool::new(false)),
        };
        assert_eq!(handle.send(Command::Quit), Err(GONE.to_owned()));
    }
}
