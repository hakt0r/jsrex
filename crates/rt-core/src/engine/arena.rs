use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::sync::Arc;

use bytes::Bytes;
use deno_core::op2;
use deno_core::v8;
use deno_core::OpState;
use rt_ring::{BufRef, Reactor};

use super::RuntimeState;

/// Stream-view ids live above every reactor arena id. A native chunk buffer
/// handed to JS is aliased from the registry below rather than from a
/// kernel-registered arena: it is only ever viewed, never sent, so it need not
/// be registered with the kernel (contracts.md §7).
const STREAM_VIEW_BASE: u32 = 0x8000_0000;

thread_local! {
    static STREAM_VIEWS: RefCell<HashMap<u32, Vec<u8>>> = RefCell::new(HashMap::new());
    static NEXT_STREAM_VIEW: Cell<u32> = const { Cell::new(STREAM_VIEW_BASE) };
}

/// Move a native chunk buffer into the stream-view registry and return the id a
/// [`BufRef`] names it by. The bytes stay in place; `op_core_release` drops them
/// once JS releases the view.
///
/// The registry is thread-local because the engine is one-runtime-per-thread:
/// like `rt-net`'s body-stream registry, ops for a runtime always run on its own
/// reactor thread, so no lock is needed.
pub(crate) fn register_stream_chunk(bytes: Vec<u8>) -> u32 {
    let id = NEXT_STREAM_VIEW.with(|next| {
        let id = next.get();
        next.set(next_stream_view(id));
        id
    });
    STREAM_VIEWS.with(|views| views.borrow_mut().insert(id, bytes));
    id
}

/// The next stream-view id, wrapped back into the stream range instead of
/// crossing into kernel-arena id space.
fn next_stream_view(id: u32) -> u32 {
    id.checked_add(1)
        .filter(|next| *next >= STREAM_VIEW_BASE)
        .unwrap_or(STREAM_VIEW_BASE)
}

/// Move a registered chunk out of the registry so it can travel as an owned
/// `Bytes` without copying. `None` when `id` is not a live stream view.
pub(crate) fn take_stream_chunk(id: u32) -> Option<Vec<u8>> {
    STREAM_VIEWS.with(|views| views.borrow_mut().remove(&id))
}

/// Resolve a response `bodyRef` to bytes for the HTTP/3 send path.
///
/// A stream chunk is moved into the `Bytes`; a kernel arena is leased for as long
/// as the `Bytes` lives and read in place; an external arena has no ownership
/// here, so it is copied (the one fallback, and never on the registered-chunk
/// path). CONTRACTS §7.
pub(crate) fn arena_body(rt: &mut RuntimeState, r: BufRef) -> io::Result<Bytes> {
    if r.arena >= STREAM_VIEW_BASE {
        let chunk = take_stream_chunk(r.arena).ok_or_else(|| unknown_arena(r.arena))?;
        rt.arena_buffers.remove(&r.arena);
        return chunk_body(chunk, r);
    }
    leased_body(&rt.reactor, r)
}

fn chunk_body(chunk: Vec<u8>, r: BufRef) -> io::Result<Bytes> {
    let body = Bytes::from(chunk);
    let start = r.offset as usize;
    let end = start
        .checked_add(r.len as usize)
        .ok_or_else(|| unknown_arena(r.arena))?;
    if end > body.len() {
        return Err(unknown_arena(r.arena));
    }
    Ok(body.slice(start..end))
}

fn leased_body(reactor: &Arc<Reactor>, r: BufRef) -> io::Result<Bytes> {
    let ptr = reactor.arena_ptr(r.arena);
    let len = reactor.arena(r.arena).len();
    let start = r.offset as usize;
    let end = start
        .checked_add(r.len as usize)
        .ok_or_else(|| unknown_arena(r.arena))?;
    if ptr.is_null() || end > len {
        return external_body(reactor, r);
    }
    if r.len == 0 {
        return Ok(Bytes::new());
    }
    // The lease keeps the slot out of the pool until the `Bytes` (and every
    // clone the h3 task holds) is dropped, so the send reads live arena memory.
    reactor.acquire(r);
    let lease = ArenaSendLease {
        reactor: Arc::clone(reactor),
        // SAFETY: `start`/`end` are in bounds for this arena (checked above).
        ptr: unsafe { ptr.add(start) },
        len: r.len as usize,
        buf: r,
    };
    Ok(Bytes::from_owner(lease))
}

fn external_body(reactor: &Reactor, r: BufRef) -> io::Result<Bytes> {
    let ext = reactor
        .external_bytes(r.arena)
        .ok_or_else(|| unknown_arena(r.arena))?;
    let start = r.offset as usize;
    let end = start
        .checked_add(r.len as usize)
        .ok_or_else(|| unknown_arena(r.arena))?;
    ext.get(start..end)
        .map(Bytes::copy_from_slice)
        .ok_or_else(|| unknown_arena(r.arena))
}

/// A lease on an arena slot, owned by a `Bytes` for the duration of the send.
struct ArenaSendLease {
    reactor: Arc<Reactor>,
    ptr: *const u8,
    len: usize,
    buf: BufRef,
}

impl AsRef<[u8]> for ArenaSendLease {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: `ptr` names `len` bytes in an arena slot whose ref this lease
        // holds, and arena memory is stable for the reactor's lifetime.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for ArenaSendLease {
    fn drop(&mut self) {
        self.reactor.release(self.buf);
    }
}

// SAFETY: the lease holds a ref on the slot, so no writer can reuse it; the
// reactor is mutex-guarded, which makes releasing from the dropping thread sound.
unsafe impl Send for ArenaSendLease {}

/// `op_core_arena` — the external-backed `ArrayBuffer` aliasing arena `id`.
///
/// The backing store is created with a **no-op deleter**: the store points
/// straight at the arena's stable allocation, so a JS `Uint8Array` over it
/// aliases kernel memory — no copy (contracts.md §7, ADR-0002). A stream-view id
/// instead aliases a native chunk buffer owned by the registry until released.
///
/// The store is cached per arena id, but only while the id still names the same
/// allocation: arenas are leased per operation and returned to a pool, and a
/// freed arena's id is reused. A stale entry would hand V8 the old, unmapped
/// pages — the use-after-free that crashed the compl-ai worker in V8's string
/// validation. The arena's refcount, not the cache, keeps the pages alive: a
/// view holds a ref until `op_core_release`/GC.
#[op2]
pub(crate) fn op_core_arena<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    id: u32,
) -> Result<v8::Local<'s, v8::ArrayBuffer>, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    arena_buffer(rt, scope, id)
}

/// The cached `ArrayBuffer` for arena `id`, also used by ops (the request-body
/// view) that hand JS a slice of registered arena memory without allocating a
/// V8-owned buffer per call.
pub(crate) fn arena_buffer<'s>(
    rt: &mut RuntimeState,
    scope: &mut v8::PinScope<'s, '_>,
    id: u32,
) -> Result<v8::Local<'s, v8::ArrayBuffer>, io::Error> {
    let (ptr, len) = arena_ptr_len(rt, id)?;
    if let Some((cached_ptr, global)) = rt.arena_buffers.get(&id) {
        if *cached_ptr == ptr as usize {
            return Ok(v8::Local::new(scope, global));
        }
    }
    // The arena outlives the view, so the backing store must never free it.
    unsafe extern "C" fn noop_deleter(_data: *mut c_void, _len: usize, _hint: *mut c_void) {}
    // SAFETY: `ptr`/`len` describe a live arena allocation owned by the reactor,
    // or a stream-view buffer owned by the registry until `op_core_release`.
    let store = unsafe {
        v8::ArrayBuffer::new_backing_store_from_ptr(
            ptr as *mut c_void,
            len,
            noop_deleter,
            std::ptr::null_mut(),
        )
    };
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store.make_shared());
    rt.arena_buffers
        .insert(id, (ptr as usize, v8::Global::new(scope, buffer)));
    Ok(buffer)
}

/// The base pointer + length of arena `id`: a kernel-registered arena, or a
/// native chunk buffer in the stream-view registry (contracts.md §7).
fn arena_ptr_len(rt: &RuntimeState, id: u32) -> Result<(*const u8, usize), io::Error> {
    if id >= STREAM_VIEW_BASE {
        return STREAM_VIEWS.with(|views| {
            let views = views.borrow();
            let bytes = views.get(&id).ok_or_else(|| unknown_arena(id))?;
            Ok((bytes.as_ptr(), bytes.len()))
        });
    }
    let ptr = rt.reactor.arena_ptr(id);
    let len = rt.reactor.arena(id).len();
    if ptr.is_null() || len == 0 {
        return Err(unknown_arena(id));
    }
    Ok((ptr, len))
}

fn unknown_arena(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt-core: unknown arena {id}"),
    )
}

/// `op_core_release` — release a [`BufRef`]: its slot is re-armed only when the
/// last ref to it is released (contracts.md §7). A stream-view id drops its
/// native buffer and the cached `ArrayBuffer` instead.
#[op2(fast)]
pub(crate) fn op_core_release(state: &mut OpState, arena: u32, offset: u32, len: u32) {
    if arena >= STREAM_VIEW_BASE {
        STREAM_VIEWS.with(|views| {
            views.borrow_mut().remove(&arena);
        });
        state
            .borrow_mut::<RuntimeState>()
            .arena_buffers
            .remove(&arena);
        return;
    }
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    rt.arena_buffers.remove(&arena);
    rt.reactor.release(BufRef { arena, offset, len });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registered_chunk_moves_into_the_body_without_copying() {
        let chunk = vec![0x5au8; 4096];
        let base = chunk.as_ptr();
        let arena = register_stream_chunk(chunk);
        let moved = take_stream_chunk(arena).expect("registered chunk");
        assert_eq!(
            moved.as_ptr(),
            base,
            "the chunk allocation must move, not copy"
        );
    }

    #[tokio::test]
    async fn an_arena_body_is_read_in_place_and_released_once() {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let arena = reactor.register_arena(4096, 1).expect("arena");
        let base = reactor.arena_ptr(arena) as *mut u8;
        let payload = b"arena-resident response";
        // SAFETY: the arena owns one 4096-byte slot and nothing else uses it.
        unsafe { std::ptr::copy_nonoverlapping(payload.as_ptr(), base, payload.len()) };
        let r = BufRef {
            arena,
            offset: 0,
            len: payload.len() as u32,
        };
        let body = leased_body(&reactor, r).expect("body");
        assert_eq!(&body[..], payload);
        assert_eq!(
            body.as_ptr(),
            base,
            "the send must read arena memory, not a copy"
        );
        drop(body);
        assert_eq!(
            reactor.reclaim(),
            1,
            "the lease must be released exactly once"
        );
    }
}
