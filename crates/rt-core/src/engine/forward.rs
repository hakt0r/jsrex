use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::sync::{oneshot, Notify};

pub(crate) const MAX_PENDING: usize = 256;

pub(crate) const MAX_INFLIGHT: usize = 1024;

pub(crate) const MAX_BATCH: usize = 64;

static REGISTRY: OnceLock<Mutex<HashMap<String, VecDeque<Job>>>> = OnceLock::new();

/// A live forward by id, whether queued or already taken by a receiver.
static INFLIGHT: OnceLock<Mutex<HashMap<u32, Arc<Cancellation>>>> = OnceLock::new();

/// Wakes blocked workers when a job lands on any channel.
static NOTIFY: Notify = Notify::const_new();

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

pub(crate) fn next_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn push(channel: String, job: Job) -> io::Result<()> {
    let mut all = registry()?;
    let queue = all.entry(channel).or_default();
    if queue.len() >= MAX_PENDING {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "rt:net: forward channel is full",
        ));
    }
    queue.push_back(job);
    drop(all);
    NOTIFY.notify_waiters();
    Ok(())
}

pub(crate) fn take(channel: &str, max: usize) -> io::Result<Vec<Job>> {
    let mut all = registry()?;
    let Some(queue) = all.get_mut(channel) else {
        return Ok(Vec::new());
    };
    let jobs: Vec<Job> = queue.drain(..queue.len().min(max)).collect();
    if queue.is_empty() {
        all.remove(channel);
    }
    Ok(jobs)
}

/// Whether `channel` has a queued job.
pub(crate) fn has(channel: &str) -> bool {
    registry()
        .map(|all| all.get(channel).is_some_and(|queue| !queue.is_empty()))
        .unwrap_or(false)
}

/// Block until `channel` has work or `timeout` passes. Returns whether work is
/// queued. The timeout is a safety net for the register/notify race; the normal
/// path is a `Notify` wake, not a poll.
pub(crate) async fn wait(channel: &str, timeout: Duration) -> bool {
    let notified = NOTIFY.notified();
    tokio::pin!(notified);
    let _ = notified.as_mut().enable();
    if has(channel) {
        return true;
    }
    tokio::select! {
        () = notified => true,
        () = tokio::time::sleep(timeout) => has(channel),
    }
}

/// Cancel a forward by id. A queued job is removed and dropped (freeing its
/// copied body); a job the receiver already took is signalled so the waiting op
/// returns and the receiver's reply slot closes on its next sweep. Returns
/// whether anything was cancelled, so a second call is a harmless `false`.
pub(crate) fn cancel(id: u32) -> bool {
    let queued = remove_queued(id);
    let live = inflight().ok().and_then(|mut all| all.remove(&id));
    if let Some(cancel) = &live {
        cancel.cancel();
    }
    queued || live.is_some()
}

fn remove_queued(id: u32) -> bool {
    let Ok(mut all) = registry() else {
        return false;
    };
    let mut removed = false;
    all.retain(|_, queue| {
        let before = queue.len();
        queue.retain(|job| job.id != id);
        removed |= queue.len() != before;
        !queue.is_empty()
    });
    removed
}

fn registry() -> io::Result<MutexGuard<'static, HashMap<String, VecDeque<Job>>>> {
    REGISTRY
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| io::Error::new(io::ErrorKind::Other, "rt:net: forward registry is poisoned"))
}

fn inflight() -> io::Result<MutexGuard<'static, HashMap<u32, Arc<Cancellation>>>> {
    INFLIGHT
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::Other,
                "rt:net: forward cancellation registry is poisoned",
            )
        })
}

/// A forwarded request plus the reply slot the worker answers through.
///
/// The body is the ADR-0007 explicit copy: an already-parsed request is not a
/// zero-copy unit, so its bytes move into this job once and never alias an arena.
pub(crate) struct Job {
    pub(crate) id: u32,
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) headers: String,
    pub(crate) trailers: String,
    pub(crate) body: Vec<u8>,
    pub(crate) reply: oneshot::Sender<ForwardedResponse>,
}

pub(crate) struct ForwardedResponse {
    pub(crate) status: u16,
    pub(crate) headers: String,
    pub(crate) body: Vec<u8>,
    pub(crate) body_file: Option<String>,
}

/// One forward the engine is waiting on. `Drop` releases its id, so a completed,
/// failed or cancelled forward never leaves a stale cancellation slot behind.
pub(crate) struct Active {
    id: u32,
    cancel: Arc<Cancellation>,
}

impl Active {
    pub(crate) fn begin(id: u32) -> io::Result<Self> {
        let cancel = Arc::new(Cancellation::new());
        let mut all = inflight()?;
        if all.contains_key(&id) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "rt:net: forward id is already in flight",
            ));
        }
        all.insert(id, Arc::clone(&cancel));
        Ok(Self { id, cancel })
    }

    pub(crate) async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        if let Ok(mut all) = inflight() {
            all.remove(&self.id);
        }
    }
}

struct Cancellation {
    cancelled: AtomicBool,
    wake: Notify,
}

impl Cancellation {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            wake: Notify::const_new(),
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.wake.notify_waiters();
    }

    /// The same enable/check dance as [`wait`]: the flag closes the window
    /// between checking and registering the `Notify` waiter.
    async fn cancelled(&self) {
        if self.cancelled.load(Ordering::Acquire) {
            return;
        }
        let notified = self.wake.notified();
        tokio::pin!(notified);
        let _ = notified.as_mut().enable();
        if self.cancelled.load(Ordering::Acquire) {
            return;
        }
        notified.await;
    }
}
