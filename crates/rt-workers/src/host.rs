//! [`WorkerHost`] — reap workers into the runtime's cells.
//!
//! The host owns the workers, not a signal registry: its two cells per worker
//! live in the runtime's [`Signals`](rt_signals::Signals) registry, so one tick's
//! arrivals and state transitions are drained by the runtime's own
//! `op_sig_drain` and applied inside one `batch()` (`contracts.md` §4).
//!
//! Two cells are allocated per worker by the engine:
//!
//! * a **messages** cell holding this tick's messages (a rich payload);
//! * a **state** cell holding the [`WorkerState`] code (a cheap value).
//!
//! Shutdown is a cascade: each worker owns a [`Scope`], and disposing it fires
//! the worker's stop signal. [`WorkerHost::shutdown`] then joins the thread.

use std::io;

use rt_async::Scope;
use rt_signals::CellId;

use crate::body::WorkerSpec;
use crate::worker::{Worker, WorkerState};
use crate::{Message, PostError, WorkerError};

/// Identifies a worker inside a [`WorkerHost`].
pub type WorkerId = u64;

/// One worker's arrivals and state for the current tick.
pub struct WorkerReport {
    pub id: WorkerId,
    pub messages_cell: CellId,
    pub state_cell: CellId,
    pub messages: Vec<Message>,
    pub state: WorkerState,
    pub state_changed: bool,
}

struct Entry {
    id: WorkerId,
    worker: Worker,
    scope: Scope,
    state_cell: CellId,
    messages_cell: CellId,
    last_state: WorkerState,
}

/// Owns the workers whose state lives in the runtime's signal registry.
pub struct WorkerHost {
    workers: Vec<Entry>,
    next_id: WorkerId,
}

impl WorkerHost {
    /// An empty host.
    pub fn new() -> Self {
        Self {
            workers: Vec::new(),
            next_id: 1,
        }
    }

    /// Spawn a worker bound to the runtime's `state_cell` and `messages_cell`.
    pub fn spawn(
        &mut self,
        spec: WorkerSpec,
        state_cell: CellId,
        messages_cell: CellId,
    ) -> io::Result<WorkerId> {
        let worker = Worker::spawn(spec)?;

        // Shutdown cascade: disposing the scope fires the worker's stop signal.
        let stop = worker.stop_controller();
        let scope = Scope::detached();
        scope.track(move || stop.abort_with("worker scope disposed"));

        let id = self.next_id;
        self.next_id += 1;
        self.workers.push(Entry {
            id,
            worker,
            scope,
            state_cell,
            messages_cell,
            last_state: WorkerState::Running,
        });
        Ok(id)
    }

    /// Post a message to a worker.
    pub fn post(&self, id: WorkerId, message: Message) -> Result<(), PostError> {
        self.worker(id).ok_or(PostError::Terminated)?.post(message)
    }

    /// The worker with `id`, if it is still hosted.
    pub fn worker(&self, id: WorkerId) -> Option<&Worker> {
        self.workers
            .iter()
            .find(|entry| entry.id == id)
            .map(|e| &e.worker)
    }

    /// Whether a worker is currently running.
    pub fn is_running(&self, id: WorkerId) -> bool {
        self.worker(id)
            .map(|worker| worker.state() == WorkerState::Running)
            .unwrap_or(false)
    }

    /// The number of hosted workers.
    pub fn len(&self) -> usize {
        self.workers.len()
    }

    /// Whether no workers are hosted.
    pub fn is_empty(&self) -> bool {
        self.workers.is_empty()
    }

    /// The once-per-tick reap: every arrival and state transition, one report
    /// per worker, coalesced for the whole tick. Never blocks; the caller writes
    /// each report into the runtime's cells so `op_sig_drain` sees it.
    pub fn poll(&mut self) -> Vec<WorkerReport> {
        let mut reports = Vec::new();

        for entry in self.workers.iter_mut() {
            let mut messages = Vec::new();
            while let Some(message) = entry.worker.try_recv() {
                messages.push(message);
            }

            let state = entry.worker.state();
            let state_changed = state != entry.last_state;
            entry.last_state = state;

            if !messages.is_empty() || state_changed {
                reports.push(WorkerReport {
                    id: entry.id,
                    messages_cell: entry.messages_cell,
                    state_cell: entry.state_cell,
                    messages,
                    state,
                    state_changed,
                });
            }
        }

        reports
    }

    /// Shut a worker down: dispose its scope (a cascade) and join its thread.
    pub fn shutdown(&mut self, id: WorkerId) -> Result<(), WorkerError> {
        let Some(index) = self.workers.iter().position(|entry| entry.id == id) else {
            return Ok(());
        };
        let mut entry = self.workers.remove(index);
        entry.scope.dispose();
        entry.worker.shutdown()
    }

    /// Shut every worker down, joining each thread.
    pub fn shutdown_all(&mut self) {
        for mut entry in self.workers.drain(..) {
            entry.scope.dispose();
            let _ = entry.worker.shutdown();
        }
    }
}

impl Default for WorkerHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WorkerHost {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}
