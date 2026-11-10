//! The runtime↔UI channel.
//!
//! GTK requires the main thread, so the UI lives on one thread and the JS
//! runtime on another. They never call into each other directly: the runtime
//! *posts* [`UiCommand`]s and *drains* [`UiEvent`]s, and the UI thread does the
//! mirror image. Sending never blocks the runtime (a full or gone UI returns the
//! command back), and events are drained whole per tick so the runtime can apply
//! them inside one `batch()` (CONTRACTS §4): one drain ⇒ one effect flush.
//!
//! ```no_run
//! let rt_ui::UiChannel { handle, commands, events, events_tx } = rt_ui::channel();
//! // runtime thread:      `handle` (send), `events` (drain)
//! // UI thread:           `commands` (drain), `events_tx` (send)
//! ```

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::Duration;

/// Bound on the runtime→UI command queue. The UI thread drains it in bulk; a
/// full queue means the UI is gone or wedged, so the runtime drops the command
/// rather than block.
pub const CHANNEL_BOUND: usize = 1024;

/// Options for opening a webview window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowOptions {
    pub title: String,
    pub width: i32,
    pub height: i32,
    /// Initial URL, if any; otherwise the window starts blank and is fed HTML.
    pub url: Option<String>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "jsrex".to_owned(),
            width: 1024,
            height: 768,
            url: None,
        }
    }
}

/// A command from the runtime to the UI thread.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    Open {
        id: u32,
        options: WindowOptions,
    },
    LoadHtml {
        id: u32,
        html: String,
    },
    Eval {
        id: u32,
        source: String,
    },
    SetTitle {
        id: u32,
        title: String,
    },
    Close {
        id: u32,
    },
    /// Tear down the UI thread (quit the GTK main loop).
    Quit,
}

/// An event from the UI thread to the runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    /// The window is up and the host is ready for commands.
    Ready {
        id: u32,
    },
    /// A document finished loading.
    Loaded {
        id: u32,
    },
    TitleChanged {
        id: u32,
        title: String,
    },
    /// A message from the page (via the page-side bridge).
    Message {
        id: u32,
        data: String,
    },
    Error {
        id: u32,
        message: String,
    },
    /// The window closed (or the UI thread is winding down).
    Closed {
        id: u32,
    },
}

impl UiEvent {
    /// The window this event belongs to.
    pub fn id(&self) -> u32 {
        match self {
            Self::Ready { id }
            | Self::Loaded { id }
            | Self::TitleChanged { id, .. }
            | Self::Message { id, .. }
            | Self::Error { id, .. }
            | Self::Closed { id } => *id,
        }
    }
}

/// The runtime's end of the command queue.
///
/// `Send + Sync + Clone`, so the runtime can hold and share it freely.
#[derive(Debug, Clone)]
pub struct UiHandle {
    tx: SyncSender<UiCommand>,
    closed: Arc<AtomicBool>,
}

impl UiHandle {
    /// Post a command to the UI thread without blocking.
    ///
    /// Returns the command back if the queue is full or the UI is gone, so the
    /// runtime can decide what to do — it is never stalled.
    pub fn send(&self, command: UiCommand) -> Result<(), UiCommand> {
        match self.tx.try_send(command) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(command)) => Err(command),
            Err(TrySendError::Disconnected(command)) => {
                self.closed.store(true, Ordering::Relaxed);
                Err(command)
            }
        }
    }

    /// Whether the UI has gone away (observed on a failed send).
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

/// The UI thread's end of the command queue.
#[derive(Debug)]
pub struct UiCommands {
    rx: Receiver<UiCommand>,
}

impl UiCommands {
    /// Take every queued command, in order, in one call.
    pub fn drain(&self) -> Vec<UiCommand> {
        let mut out = Vec::new();
        while let Ok(command) = self.rx.try_recv() {
            out.push(command);
        }
        out
    }

    /// Block up to `timeout` for a command (used by a polling UI loop).
    pub fn recv_timeout(&self, timeout: Duration) -> Option<UiCommand> {
        self.rx.recv_timeout(timeout).ok()
    }
}

/// The runtime's end of the event stream.
#[derive(Debug)]
pub struct UiEvents {
    rx: Receiver<UiEvent>,
}

impl UiEvents {
    /// Take every queued event, in order, in one call (the batch rule, §4).
    pub fn drain(&self) -> Vec<UiEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            out.push(event);
        }
        out
    }

    /// Block up to `timeout` for an event.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<UiEvent> {
        self.rx.recv_timeout(timeout).ok()
    }
}

/// The UI thread's end of the event stream. `Clone` so the host can hand clones
/// to GTK signal handlers.
#[derive(Debug, Clone)]
pub struct UiEventSender {
    tx: Sender<UiEvent>,
}

impl UiEventSender {
    /// Post an event to the runtime. A gone runtime is not an error here.
    pub fn send(&self, event: UiEvent) {
        let _ = self.tx.send(event);
    }
}

/// Both ends of one runtime↔UI channel.
///
/// The runtime keeps [`handle`](Self::handle) and [`events`](Self::events); the
/// UI thread owns [`commands`](Self::commands) and [`events_tx`](Self::events_tx).
#[derive(Debug)]
pub struct UiChannel {
    pub handle: UiHandle,
    pub commands: UiCommands,
    pub events: UiEvents,
    pub events_tx: UiEventSender,
}

/// Create a runtime↔UI channel. See [`UiChannel`] for who owns which end.
pub fn channel() -> UiChannel {
    let (command_tx, command_rx) = mpsc::sync_channel(CHANNEL_BOUND);
    let (event_tx, event_rx) = mpsc::channel();
    UiChannel {
        handle: UiHandle {
            tx: command_tx,
            closed: Arc::new(AtomicBool::new(false)),
        },
        commands: UiCommands { rx: command_rx },
        events: UiEvents { rx: event_rx },
        events_tx: UiEventSender { tx: event_tx },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip_in_order() {
        let UiChannel {
            handle,
            commands,
            events: _events,
            events_tx: _tx,
        } = channel();

        assert!(handle
            .send(UiCommand::SetTitle {
                id: 1,
                title: "a".into()
            })
            .is_ok());
        assert!(handle
            .send(UiCommand::SetTitle {
                id: 1,
                title: "b".into()
            })
            .is_ok());
        assert!(handle.send(UiCommand::Close { id: 1 }).is_ok());

        assert_eq!(
            commands.drain(),
            vec![
                UiCommand::SetTitle {
                    id: 1,
                    title: "a".into()
                },
                UiCommand::SetTitle {
                    id: 1,
                    title: "b".into()
                },
                UiCommand::Close { id: 1 },
            ]
        );
        assert!(commands.drain().is_empty(), "a second drain yields nothing");
    }

    #[test]
    fn events_are_drained_as_one_batch() {
        let UiChannel {
            handle: _handle,
            commands: _commands,
            events,
            events_tx,
        } = channel();

        events_tx.send(UiEvent::Ready { id: 2 });
        events_tx.send(UiEvent::Message {
            id: 2,
            data: "hi".into(),
        });
        assert_eq!(
            events.drain(),
            vec![
                UiEvent::Ready { id: 2 },
                UiEvent::Message {
                    id: 2,
                    data: "hi".into()
                }
            ]
        );
        assert_eq!(events.drain().first().map(|event| event.id()), None);
        assert!(events.drain().is_empty());
    }

    #[test]
    fn a_gone_ui_does_not_block_the_runtime() {
        let UiChannel {
            handle,
            commands,
            events: _events,
            events_tx: _tx,
        } = channel();

        // Drop the UI's receiver; the next send fails fast and marks closed.
        drop(commands);
        assert_eq!(
            handle.send(UiCommand::Close { id: 3 }),
            Err(UiCommand::Close { id: 3 }),
            "the command is handed back, not lost"
        );
        assert!(handle.is_closed());
    }

    #[test]
    fn window_options_default_is_sane() {
        let options = WindowOptions::default();
        assert_eq!(options.title, "jsrex");
        assert!(options.width > 0 && options.height > 0);
        assert!(options.url.is_none());
    }
}
