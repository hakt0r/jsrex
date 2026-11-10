//! The Web Locks API. One process-global manager backs every runtime in the
//! process, so a lock taken by a worker excludes the main runtime. Requests are
//! queued FIFO per name; a grant is a `tokio::sync::oneshot` wakeup, so waiters
//! sleep in the async op instead of polling.
//!
//! Each runtime tracks the requests it has in flight in `LocksState`; dropping
//! that state (runtime teardown) removes queued requests and releases held
//! locks, so a dead peer never blocks the rest of the process.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, OnceLock};

use deno_core::{op2, OpState};
use tokio::sync::oneshot;

use crate::engine::RuntimeState;

static MANAGER: OnceLock<Mutex<Manager>> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Exclusive,
    Shared,
}

impl Mode {
    fn parse(value: &str) -> io::Result<Self> {
        match value {
            "exclusive" => Ok(Self::Exclusive),
            "shared" => Ok(Self::Shared),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("jsrex: unknown lock mode {other}"),
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Exclusive => "exclusive",
            Self::Shared => "shared",
        }
    }
}

pub(crate) enum Decision {
    Granted,
    Unavailable,
    Waiting(oneshot::Receiver<()>),
}

#[derive(Default)]
struct Manager {
    locks: HashMap<String, LockState>,
}

#[derive(Default)]
struct LockState {
    holders: Vec<Holder>,
    queue: VecDeque<Waiter>,
}

struct Holder {
    request_id: String,
    client_id: String,
    mode: Mode,
}

struct Waiter {
    request_id: String,
    client_id: String,
    mode: Mode,
    grant: oneshot::Sender<()>,
}

impl LockState {
    fn available(&self, mode: Mode) -> bool {
        self.queue.is_empty() && self.can_hold(mode)
    }

    fn can_hold(&self, mode: Mode) -> bool {
        match mode {
            Mode::Exclusive => self.holders.is_empty(),
            Mode::Shared => !self
                .holders
                .iter()
                .any(|holder| holder.mode == Mode::Exclusive),
        }
    }

    fn grant_ready(&mut self) {
        while let Some(front) = self.queue.front() {
            if !self.can_hold(front.mode) {
                break;
            }
            let Some(waiter) = self.queue.pop_front() else {
                break;
            };
            if waiter.grant.send(()).is_ok() {
                self.holders.push(Holder {
                    request_id: waiter.request_id,
                    client_id: waiter.client_id,
                    mode: waiter.mode,
                });
            }
        }
    }
}

pub(crate) fn request(
    name: &str,
    client_id: &str,
    request_id: &str,
    mode: Mode,
    if_available: bool,
) -> io::Result<Decision> {
    let mut all = manager()?;
    let lock = all.locks.entry(name.to_string()).or_default();
    if if_available {
        if lock.available(mode) {
            lock.holders.push(holder(request_id, client_id, mode));
            return Ok(Decision::Granted);
        }
        return Ok(Decision::Unavailable);
    }
    let (grant, receiver) = oneshot::channel();
    lock.queue.push_back(Waiter {
        request_id: request_id.to_string(),
        client_id: client_id.to_string(),
        mode,
        grant,
    });
    lock.grant_ready();
    Ok(Decision::Waiting(receiver))
}

pub(crate) fn remove(name: &str, request_id: &str) -> io::Result<bool> {
    let mut all = manager()?;
    let Some(lock) = all.locks.get_mut(name) else {
        return Ok(false);
    };
    let holders = lock.holders.len();
    lock.holders
        .retain(|holder| holder.request_id != request_id);
    let queue = lock.queue.len();
    lock.queue.retain(|waiter| waiter.request_id != request_id);
    let removed = holders != lock.holders.len() || queue != lock.queue.len();
    if removed {
        lock.grant_ready();
    }
    Ok(removed)
}

pub(crate) fn query() -> io::Result<deno_core::serde_json::Value> {
    let all = manager()?;
    let mut held = Vec::new();
    let mut pending = Vec::new();
    for (name, lock) in &all.locks {
        held.extend(
            lock.holders
                .iter()
                .map(|holder| entry(name, holder.mode, &holder.client_id)),
        );
        pending.extend(
            lock.queue
                .iter()
                .map(|waiter| entry(name, waiter.mode, &waiter.client_id)),
        );
    }
    let mut map = deno_core::serde_json::Map::new();
    map.insert("held".to_string(), held.into());
    map.insert("pending".to_string(), pending.into());
    Ok(deno_core::serde_json::Value::Object(map))
}

fn manager() -> io::Result<MutexGuard<'static, Manager>> {
    MANAGER
        .get_or_init(|| Mutex::new(Manager::default()))
        .lock()
        .map_err(|_| io::Error::other("jsrex: web locks manager is poisoned"))
}

fn holder(request_id: &str, client_id: &str, mode: Mode) -> Holder {
    Holder {
        request_id: request_id.to_string(),
        client_id: client_id.to_string(),
        mode,
    }
}

fn entry(name: &str, mode: Mode, client_id: &str) -> deno_core::serde_json::Value {
    let mut map = deno_core::serde_json::Map::new();
    map.insert("name".to_string(), name.into());
    map.insert("mode".to_string(), mode.as_str().into());
    map.insert("clientId".to_string(), client_id.into());
    deno_core::serde_json::Value::Object(map)
}

#[derive(Default)]
pub(crate) struct LocksState {
    active: HashMap<String, String>,
}

impl LocksState {
    pub(crate) fn track(&mut self, name: &str, request_id: &str) {
        self.active.insert(request_id.to_string(), name.to_string());
    }

    pub(crate) fn forget(&mut self, request_id: &str) {
        self.active.remove(request_id);
    }
}

impl Drop for LocksState {
    fn drop(&mut self) {
        for (request_id, name) in self.active.drain() {
            let _ = remove(&name, &request_id);
        }
    }
}

struct CancelGuard {
    name: String,
    request_id: String,
    armed: bool,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = remove(&self.name, &self.request_id);
        }
    }
}

#[op2]
pub(crate) async fn op_web_locks_acquire(
    state: Rc<RefCell<OpState>>,
    #[string] name: String,
    #[string] client_id: String,
    #[string] request_id: String,
    #[string] mode: String,
    if_available: bool,
) -> Result<bool, io::Error> {
    let mode = Mode::parse(&mode)?;
    let decision = request(&name, &client_id, &request_id, mode, if_available)?;
    match decision {
        Decision::Unavailable => Ok(false),
        Decision::Granted => {
            track(&state, &name, &request_id);
            Ok(true)
        }
        Decision::Waiting(receiver) => {
            track(&state, &name, &request_id);
            let mut guard = CancelGuard {
                name,
                request_id: request_id.clone(),
                armed: true,
            };
            let granted = receiver.await.is_ok();
            guard.armed = false;
            if !granted {
                forget(&state, &request_id);
            }
            Ok(granted)
        }
    }
}

#[op2(fast)]
pub(crate) fn op_web_locks_release(
    state: &mut OpState,
    #[string] name: String,
    #[string] request_id: String,
) -> Result<bool, io::Error> {
    let removed = remove(&name, &request_id)?;
    state.borrow_mut::<RuntimeState>().locks.forget(&request_id);
    Ok(removed)
}

#[op2]
#[serde]
pub(crate) fn op_web_locks_query() -> Result<deno_core::serde_json::Value, io::Error> {
    query()
}

fn track(state: &Rc<RefCell<OpState>>, name: &str, request_id: &str) {
    state
        .borrow_mut()
        .borrow_mut::<RuntimeState>()
        .locks
        .track(name, request_id);
}

fn forget(state: &Rc<RefCell<OpState>>, request_id: &str) {
    state
        .borrow_mut()
        .borrow_mut::<RuntimeState>()
        .locks
        .forget(request_id);
}
