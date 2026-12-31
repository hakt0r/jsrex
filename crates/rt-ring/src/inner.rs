use std::collections::HashMap;
use std::io;

use io_uring::IoUring;

use crate::arena::{AlignedMem, Arena, ExtMem};
use crate::eval::Slab;
use crate::recv::{setup_recv, RecvSource};
use crate::{ArenaId, BufRef, Completion, OpId, Ucred};

/// A returned arena kept for reuse, tagged with its geometry so only a matching
/// request is served from it.
pub(crate) struct PooledArena {
    pub(crate) slot: usize,
    pub(crate) count: usize,
    pub(crate) id: ArenaId,
}

/// Upper bound on arenas pooled per geometry. Past this a returned arena is
/// freed outright, so a burst of concurrent requests does not pin memory for
/// the reactor's whole life.
const POOL_LIMIT: usize = 8;
/// Total bytes the reuse pool may hold. The geometry set is unbounded (one
/// arena per requested size), so a per-geometry cap alone leaves one arena of
/// every shape ever used resident for the process's life.
const POOL_BYTES_MAX: usize = 64 * 1024 * 1024;

pub(crate) struct Inner {
    pub(crate) ring: IoUring,
    pub(crate) slab: Slab,
    /// Payload refs for completed ops, in arrival order.
    pub(crate) ready: Vec<(OpId, BufRef)>,
    /// Descriptors delivered by `RecvMsgFd` completions, one entry per payload
    /// ref in `ready` (possibly empty), in arrival order.
    pub(crate) ready_fds: Vec<(OpId, Vec<std::os::unix::io::OwnedFd>)>,
    /// Credentials delivered by a `RecvMsgFd` completion with `SO_PASSCRED`,
    /// paired with `ready_fds`/`ready` in arrival order.
    pub(crate) ready_creds: Vec<(OpId, Option<Ucred>)>,
    /// Completions reaped by one waiter but not meant for it. They are handed
    /// back out by the next [`drain`](crate::Reactor::drain), so two concurrent
    /// async ops cannot steal each other's completions.
    pub(crate) retained: Vec<Completion>,
    /// Completions an awaiter could not route; the next tick takes them first.
    pub(crate) deferred: Vec<Completion>,
    /// Arenas by id. A dropped arena leaves a `None` tombstone so every other
    /// id (and its fixed-buffer index) stays valid for in-flight ops.
    pub(crate) arenas: Vec<Option<Arena>>,
    /// Tombstoned ids, reused by the next [`add_arena`] so the table stays
    /// bounded under sustained register/drop churn.
    pub(crate) free_ids: Vec<ArenaId>,
    /// Arenas asked to be freed while a slot was still in use; [`reclaim`] frees
    /// them once their refcounts reach zero.
    pub(crate) pending_drop: Vec<ArenaId>,
    /// Returned arenas available for reuse, by geometry. The register/drop churn
    /// of per-request arenas is replaced by handing a matching arena back out.
    pub(crate) pool: Vec<PooledArena>,
    /// Arenas asked to return to [`pool`] while a slot was still in use;
    /// [`reclaim`] pools them once their refcounts reach zero.
    pub(crate) pending_pool: Vec<ArenaId>,
    /// Caller-owned external memory regions, addressable as arenas.
    pub(crate) ext: HashMap<ArenaId, ExtMem>,
    pub(crate) next_ext: u32,
    /// Internal arena backing `Statx` results.
    pub(crate) statx_arena: ArenaId,
    pub(crate) recv: Option<RecvSource>,
    /// Dedicated multicast-`recvmsg` (UDP) buffer source, in
    /// [`UDP_RECV_BUF_GROUP`](crate::UDP_RECV_BUF_GROUP). Sized for a full
    /// datagram so large datagrams are not truncated by the TCP recv pool.
    pub(crate) udp_recv: Option<RecvSource>,
    /// Dedicated fd-passing `RecvMsgFd` buffer source, in
    /// [`FD_RECV_BUF_GROUP`](crate::FD_RECV_BUF_GROUP).
    pub(crate) fd_recv: Option<RecvSource>,
    /// Test hook: when false, force the classic recv fallback.
    pub(crate) prefer_buf_ring: bool,
    pub(crate) cq_scratch: Vec<(u64, i32, u32)>,
    /// Batched SQEs pushed but not yet handed to the kernel. `submit()` always
    /// syscalls, so an empty batch must not enter a second time in the same tick.
    pub(crate) sq_dirty: bool,
    pub(crate) rearm_scratch: Vec<u16>,
    pub(crate) udp_rearm_scratch: Vec<u16>,
    pub(crate) fd_rearm_scratch: Vec<u16>,
    /// Count of `register_buffers`/`register_buffers_update` syscalls issued,
    /// for asserting that steady-state traffic stops registering arenas.
    pub(crate) reg_syscalls: u64,
}

mod inner_1;
mod rearm_source_2;
pub(crate) use rearm_source_2::*;
