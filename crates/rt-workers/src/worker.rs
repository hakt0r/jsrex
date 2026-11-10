//! The parent-side worker handle: spawn on an OS thread and pass messages.

use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use rt_async::AbortController;

use crate::body::{WorkerContext, WorkerSpec};
use crate::{Message, PostError, WorkerError};

/// Lifecycle of a worker, cheap enough to mirror into a signal cell as a `u8`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkerState {
    /// The worker thread is alive and its body has not returned.
    Running,
    /// The worker thread has finished (its body returned, or it panicked).
    Terminated,
}

impl WorkerState {
    /// A compact encoding for a native signal cell.
    pub fn as_u8(self) -> u8 {
        match self {
            WorkerState::Running => 0,
            WorkerState::Terminated => 1,
        }
    }
}

/// A worker running on its own OS thread.
///
/// The thread runs a [`WorkerBody`](crate::WorkerBody); the parent sends and
/// receives [`Message`]s over channels. `Worker` itself is the low-level handle —
/// a runtime uses [`crate::WorkerHost`], which mirrors worker state and arrivals
/// into signals.
pub struct Worker {
    name: Option<String>,
    thread: Option<JoinHandle<()>>,
    to_worker: Mutex<Option<Sender<Message>>>,
    from_worker: Mutex<Receiver<Message>>,
    stop: AbortController,
    started: Instant,
}

impl Worker {
    /// Spawn a worker: start its thread and hand the body its context.
    pub fn spawn(spec: WorkerSpec) -> io::Result<Self> {
        let (to_worker_tx, to_worker_rx) = mpsc::channel::<Message>();
        let (from_worker_tx, from_worker_rx) = mpsc::channel::<Message>();

        let stop = AbortController::new();
        let signal = stop.signal();
        let WorkerSpec { name, body } = spec;

        let mut builder = thread::Builder::new();
        if let Some(name) = &name {
            builder = builder.name(name.clone());
        }
        let thread = builder.spawn(move || {
            let ctx = WorkerContext {
                inbound: to_worker_rx,
                outbound: from_worker_tx,
                signal,
            };
            body.run(ctx);
        })?;

        Ok(Self {
            name,
            thread: Some(thread),
            to_worker: Mutex::new(Some(to_worker_tx)),
            from_worker: Mutex::new(from_worker_rx),
            stop,
            started: Instant::now(),
        })
    }

    /// The worker's name, if one was given.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Whether the worker thread is still alive.
    pub fn state(&self) -> WorkerState {
        match &self.thread {
            Some(thread) if !thread.is_finished() => WorkerState::Running,
            _ => WorkerState::Terminated,
        }
    }

    /// How long the worker has been alive.
    pub fn uptime(&self) -> std::time::Duration {
        self.started.elapsed()
    }

    /// Whether the worker thread has finished.
    pub fn is_finished(&self) -> bool {
        matches!(self.state(), WorkerState::Terminated)
    }

    /// Send a message to the worker.
    pub fn post(&self, message: Message) -> Result<(), PostError> {
        let guard = self.to_worker.lock().unwrap();
        match guard.as_ref() {
            Some(sender) => match sender.send(message) {
                Ok(()) => Ok(()),
                // The body returned and dropped its receiver.
                Err(_) => Err(PostError::Disconnected),
            },
            None => Err(PostError::Terminated),
        }
    }

    /// Non-blocking receive of one message from the worker.
    pub fn try_recv(&self) -> Option<Message> {
        self.from_worker.lock().unwrap().try_recv().ok()
    }

    /// A clone of the controller that asks the worker to stop. Tracking this in
    /// a scope makes shutdown a cascade of disposals.
    pub fn stop_controller(&self) -> AbortController {
        self.stop.clone()
    }

    /// Ask the worker to stop without joining it: fire the stop signal and close
    /// the inbound channel so a blocked body unblocks.
    pub fn request_stop(&self) {
        self.stop.abort_with("worker stop requested");
        self.to_worker.lock().unwrap().take();
    }

    /// Stop the worker and join its thread.
    ///
    /// Returns [`WorkerError::Panicked`] if the body panicked. After this the
    /// worker is [`WorkerState::Terminated`] and no further messages can be
    /// posted.
    pub fn shutdown(&mut self) -> Result<(), WorkerError> {
        self.request_stop();
        match self.thread.take() {
            Some(thread) => thread.join().map_err(|_| WorkerError::Panicked),
            None => Ok(()),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Best-effort teardown that never blocks: unblock a blocked body and
        // detach the thread handle if the caller did not `shutdown`.
        self.request_stop();
        let _ = self.thread.take();
    }
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker")
            .field("name", &self.name)
            .field("state", &self.state())
            .finish()
    }
}
