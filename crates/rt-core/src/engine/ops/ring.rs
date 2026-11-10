use super::super::BufRefArg;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deno_core::op2;
use deno_core::OpState;
use rt_ring::{ArenaId, BufRef, Completion, FdRef, Op, OpId, Reactor};
use rt_signals::{CellId, Signals};

use super::super::{RuntimeState, Submitted, READ_COUNT, READ_SLOT};

/// Bridges `rt_ring::Completion`s into the signals registry for rt-core's own
/// low-level `op_ring_*` ops.
///
/// Each op this source submits gets a cheap (`f64`) result cell. Payload-bearing
/// ops (read/statx) deliver a [`BufRef`] through [`Reactor::take_refs`]; the
/// low-level ops have no JS consumer, so the ref is released immediately (the
/// bytes are genuinely unused, not lost). Only completions whose op *this source*
/// owns are touched, so the net server's receive refs are never stolen.
pub(crate) struct ReactorSource {
    reactor: Arc<Reactor>,
    cells: HashMap<OpId, CellId>,
    owned: HashSet<OpId>,
    /// Scratch arena behind `op_ring_read` (registered lazily).
    read_arena: Option<ArenaId>,
    /// Free read slots, allocated LIFO so a slot is never handed out again while
    /// an earlier read into it is still in flight.
    read_free: Vec<u32>,
    /// Slot leased by each in-flight read, returned when its CQE is reaped.
    read_slots: HashMap<OpId, u32>,
}

impl ReactorSource {
    pub(crate) fn new(reactor: Arc<Reactor>) -> Self {
        Self {
            reactor,
            cells: HashMap::new(),
            owned: HashSet::new(),
            read_arena: None,
            read_free: (0..READ_COUNT as u32).rev().collect(),
            read_slots: HashMap::new(),
        }
    }

    /// Submit a non-read `op`, allocating the cell that will carry its result.
    pub(crate) fn submit(&mut self, signals: &mut Signals, op: Op) -> io::Result<(OpId, CellId)> {
        let id = self.reactor.submit(op)?;
        let cell = signals.alloc(f64::NAN);
        self.cells.insert(id, cell);
        self.owned.insert(id);
        Ok((id, cell))
    }

    /// Submit a read that writes straight into a scratch arena slot.
    pub(crate) fn submit_read(
        &mut self,
        signals: &mut Signals,
        fd: FdRef,
        len: u32,
        offset: u64,
    ) -> io::Result<(OpId, CellId)> {
        let arena = match self.read_arena {
            Some(arena) => arena,
            None => {
                let arena = self.reactor.register_arena(READ_SLOT, READ_COUNT)?;
                self.read_arena = Some(arena);
                arena
            }
        };
        let slot = self.read_free.pop().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt:ring: every read slot is in flight; drain completions first",
            )
        })?;
        let id =
            match self
                .reactor
                .submit_read_into(fd, arena, slot, len.min(READ_SLOT as u32), offset)
            {
                Ok(id) => id,
                Err(error) => {
                    self.read_free.push(slot);
                    return Err(error);
                }
            };
        let cell = signals.alloc(f64::NAN);
        self.cells.insert(id, cell);
        self.owned.insert(id);
        self.read_slots.insert(id, slot);
        Ok((id, cell))
    }

    /// Map already-reaped completions onto their cells. Non-blocking.
    pub(crate) fn apply(&mut self, completions: &[Completion], signals: &mut Signals) {
        for completion in completions {
            if !self.owned.contains(&completion.op) {
                continue;
            }
            // Release payload refs before retiring ownership: a multishot op
            // keeps producing ref-bearing completions after its first one.
            for r in self.reactor.take_refs(completion.op) {
                self.reactor.release(r);
            }
            if !completion.more() {
                self.owned.remove(&completion.op);
            }
            if let Some(cell) = self.cells.remove(&completion.op) {
                signals.set::<f64>(cell, f64::from(completion.result));
            }
            if let Some(slot) = self.read_slots.remove(&completion.op) {
                self.read_free.push(slot);
            }
        }
    }

    /// Drain the ring and map the completions. Used by tests and by any caller
    /// that owns the reactor drain on its own.
    #[allow(dead_code)]
    pub(crate) fn tick(&mut self, signals: &mut Signals) -> usize {
        let mut completions: Vec<Completion> = Vec::new();
        self.reactor.drain(&mut completions);
        self.apply(&completions, signals);
        completions.len()
    }
}

pub(crate) fn cstring(path: String) -> io::Result<CString> {
    CString::new(path).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains an interior NUL byte",
        )
    })
}

pub(crate) fn fd_ref(fd: i32, fixed: bool) -> FdRef {
    if fixed {
        FdRef::fixed(fd as u32)
    } else {
        FdRef::raw(fd)
    }
}

/// One reactor drain plus routing to every watcher table. Returns how many
/// completions were reaped. Shared by `op_ring_drain` (the JS tick) and
/// `op_core_wait` (which drains natively and only hands control back to JS when
/// the drain produced something JS-visible).
pub(crate) fn drain_route(rt: &mut RuntimeState) -> u32 {
    let RuntimeState {
        signals,
        reactor,
        ring,
        os,
        timers,
        metrics,
        files,
        envs,
        servers,
        http_servers,
        http_pinned,
        http_file_watches,
        http_watch_seen,
        quic,
        completions,
        ..
    } = rt;

    completions.clear();
    reactor.drain(completions);
    rt_http::sweep_idle(reactor);

    ring.apply(completions, signals);
    os.apply(completions, signals);
    for watcher in files.values_mut() {
        watcher.on_completions(completions, signals);
    }
    for watcher in envs.values_mut() {
        watcher.refresh(signals);
    }
    for server in servers.values_mut() {
        server.tick(signals, completions);
    }
    for (id, server) in http_servers.iter_mut() {
        if let Err(error) = server.tick(signals, completions) {
            log_tick_failure(*id, &error);
        }
    }
    quic.tick(signals, completions);

    // Release JS buffers whose zero-copy body has been fully sent (the external
    // arena was already unregistered by the server).
    for server in servers.values_mut() {
        for id in server.take_released_ext() {
            http_pinned.remove(&id);
        }
    }

    // Hot certificate reload: when a watched cert/key file changed this tick,
    // re-read the server's file-backed identities and swap them in
    // (CONTRACTS §7 is unaffected: only new handshakes see the new cert).
    if !http_file_watches.is_empty() {
        let key = |r: Option<BufRef>| r.map(|r| (r.arena, r.offset, r.len));
        let mut dirty: Vec<u32> = Vec::new();
        for (sid, cells) in http_file_watches.iter() {
            let mut changed = false;
            for &cell in cells {
                let cur = signals.get::<Option<BufRef>>(cell).copied().flatten();
                let prev = http_watch_seen.get(&cell).copied().flatten();
                if key(cur) != key(prev) {
                    http_watch_seen.insert(cell, cur);
                    changed = true;
                }
            }
            if changed {
                dirty.push(*sid);
            }
        }
        for sid in dirty {
            if let Some(server) = http_servers.get_mut(&sid) {
                let _ = server.reload();
            }
        }
    }

    let now = Instant::now();
    for timer in timers.iter_mut() {
        timer.poll_at(now, signals);
    }
    if let Some(metrics) = metrics.as_mut() {
        metrics.poll_at(signals);
    }

    // Every release made while routing this tick (server recv refs, fetch bodies,
    // TLS ciphertext) returns to the pool here, in one pass — never per buffer.
    reactor.reclaim();

    completions.len() as u32
}

/// Report a failed HTTPS tick without flooding the log: the loop can tick
/// thousands of times per second and a persistent failure would otherwise bury
/// everything else. One line per server per five seconds is enough to see it.
fn log_tick_failure(id: u32, error: &io::Error) {
    use std::sync::{Mutex, OnceLock};

    static LAST: OnceLock<Mutex<Option<(u32, Instant)>>> = OnceLock::new();
    let gate = LAST.get_or_init(|| Mutex::new(None));
    let Ok(mut last) = gate.lock() else {
        return;
    };
    let now = Instant::now();
    if last.is_some_and(|(seen, at)| seen == id && now.duration_since(at) < Duration::from_secs(5))
    {
        return;
    }
    *last = Some((id, now));
    eprintln!("jsrex: http server {id} tick failed: {error}");
}

/// `op_ring_drain` — the once-per-tick reactor drain.
///
/// Reaps every ready completion once (never blocking), then routes them to every
/// watcher table: the ring→cell map, the OS watchers, and the filesystem
/// watchers. Timers and metrics are polled here too. Everything writes through
/// `Signals::set`, so the whole tick lands as one update batch that
/// `op_sig_drain` then hands to JS inside a single `batch()` (`contracts.md` §4).
///
/// Returns how many completions were drained.
#[op2(fast)]
pub(crate) fn op_ring_drain(state: &mut OpState) -> u32 {
    drain_route(&mut *state.borrow_mut::<RuntimeState>())
}

#[op2]
#[serde]
pub(crate) fn op_ring_openat(
    state: &mut OpState,
    dirfd: i32,
    #[string] path: String,
    flags: i32,
    mode: u32,
) -> Result<Submitted, io::Error> {
    let path = cstring(path)?;
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::OpenAt {
        dirfd,
        path,
        flags,
        mode,
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_read(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
    len: u32,
    offset: f64,
) -> Result<Submitted, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    rt.ring
        .submit_read(&mut rt.signals, fd_ref(fd, fixed), len, offset as u64)
}

#[op2]
#[serde]
pub(crate) fn op_ring_write(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
    offset: f64,
    #[serde] buf: BufRefArg,
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Write {
        fd: fd_ref(fd, fixed),
        buf: buf.into(),
        offset: offset as u64,
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_statx(
    state: &mut OpState,
    dirfd: i32,
    #[string] path: String,
    flags: i32,
    mask: u32,
) -> Result<Submitted, io::Error> {
    let path = cstring(path)?;
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Statx {
        dirfd,
        path,
        flags,
        mask,
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_accept(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
    multishot: bool,
    flags: i32,
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Accept {
        fd: fd_ref(fd, fixed),
        multishot,
        flags,
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_recv(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Recv {
        fd: fd_ref(fd, fixed),
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_send(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
    #[serde] buf: BufRefArg,
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Send {
        fd: fd_ref(fd, fixed),
        buf: buf.into(),
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_connect(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
    #[buffer] addr: &[u8],
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Connect {
        fd: fd_ref(fd, fixed),
        addr: addr.to_vec(),
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_timeout(state: &mut OpState, #[smi] ms: u32) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Timeout {
        duration: Duration::from_millis(u64::from(ms)),
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_cancel(state: &mut OpState, target: f64) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Cancel {
        target: target as OpId,
    })?;
    Ok((op, cell))
}
