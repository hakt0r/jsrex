//! The zero-copy message bus ops (`rt-bus`).
//!
//! The arena is one POSIX shared-memory segment every process maps. Payloads
//! never cross an op: `op_bus_drain` returns `(offset, len)` pairs and JS builds
//! views over the same `SharedArrayBuffer` it already holds (`contracts.md` §7).

use std::io;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use deno_core::{op2, v8, OpState};

use rt_bus::{self as bus, Frame, MemberId, Segment};

use super::super::RuntimeState;

/// The arena's backing store, built once over the leaked segment so every
/// runtime gets its own `SharedArrayBuffer` over the same bytes.
fn store() -> &'static Mutex<Option<v8::SharedRef<v8::BackingStore>>> {
    static STORE: OnceLock<Mutex<Option<v8::SharedRef<v8::BackingStore>>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(None))
}

pub(crate) fn store_for(segment: &'static bus::Segment) -> v8::SharedRef<v8::BackingStore> {
    let mut slot = lock();
    slot.get_or_insert_with(|| shared_store(segment)).clone()
}

fn shared_store(segment: &'static bus::Segment) -> v8::SharedRef<v8::BackingStore> {
    // SAFETY: the segment is leaked for the life of the process, so the memory
    // outlives every view V8 makes of it. V8 is allowed to read and write inside
    // the mapping; the deleter does nothing because the segment is not V8's.
    let unique = unsafe {
        v8::SharedArrayBuffer::new_backing_store_from_ptr(
            segment.base().cast(),
            segment.len(),
            no_delete,
            std::ptr::null_mut(),
        )
    };
    v8::SharedRef::from(unique)
}

unsafe extern "C" fn no_delete(
    _data: *mut std::ffi::c_void,
    _len: usize,
    _ctx: *mut std::ffi::c_void,
) {
}

/// `op_bus_open` — join (or create) the named bus and return its arena. An empty
/// name uses `JSREX_BUS`, or `default`.
#[op2]
pub(crate) fn op_bus_open<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    #[string] name: String,
) -> Result<v8::Local<'s, v8::Value>, io::Error> {
    let name = resolve_name(name);
    let segment = bus::open(&name)?;
    Ok(arena_for(state, scope, segment).into())
}

/// Open the process bus (creating it when needed) for a user that only carries
/// byte signals and never calls `op_bus_open` itself.
pub(crate) fn ensure_open() -> io::Result<&'static Segment> {
    bus::open(&resolve_name(String::new()))
}

/// The bus arena as a V8 value, cached per runtime so every view (`busArena`
/// and a shared byte signal's `.buffer`) is the same `SharedArrayBuffer`.
pub(crate) fn arena<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::SharedArrayBuffer>, io::Error> {
    let segment = ensure_open()?;
    Ok(arena_for(state, scope, segment))
}

fn arena_for<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    segment: &'static Segment,
) -> v8::Local<'s, v8::SharedArrayBuffer> {
    let store = store_for(segment);
    let rt = state.borrow_mut::<RuntimeState>();
    if let Some(arena) = &rt.bus_arena {
        return v8::Local::new(scope, arena);
    }
    let arena = v8::SharedArrayBuffer::with_backing_store(scope, &store);
    rt.bus_arena = Some(v8::Global::new(scope, arena));
    arena
}

/// `op_bus_join` — put this runtime on the bus, once.
#[op2(fast)]
pub(crate) fn op_bus_join(state: &mut OpState) {
    let rt = state.borrow_mut::<RuntimeState>();
    if rt.bus.is_some() {
        return;
    }
    if let Ok(id) = bus::join() {
        rt.bus = Some(id);
    }
}

/// `op_bus_leave` — leave the bus, releasing every frame this runtime holds.
#[op2(fast)]
pub(crate) fn op_bus_leave(state: &mut OpState) {
    let rt = state.borrow_mut::<RuntimeState>();
    if let Some(id) = rt.bus.take() {
        bus::leave(id);
    }
}

#[op2(fast)]
pub(crate) fn op_bus_subscribe(
    state: &mut OpState,
    #[string] topic: String,
) -> Result<(), io::Error> {
    bus::subscribe(member(state)?, &topic)
}

#[op2(fast)]
pub(crate) fn op_bus_unsubscribe(
    state: &mut OpState,
    #[string] topic: String,
) -> Result<(), io::Error> {
    bus::unsubscribe(member(state)?, &topic)
}

/// `op_bus_publish` — copy `bytes` into the segment once and hand a frame to
/// every subscriber. Returns the inboxes reached (`0` when the payload was
/// dropped or nobody listens).
#[op2(fast)]
pub(crate) fn op_bus_publish(#[string] topic: String, #[buffer] bytes: &[u8]) -> u32 {
    bus::publish(&topic, bytes) as u32
}

/// `op_bus_drain` — this tick's arrivals as `[topic, offset, len]` triples.
#[op2]
#[serde]
pub(crate) fn op_bus_drain(state: &mut OpState) -> Vec<(String, u32, u32)> {
    let Some(id) = state.borrow_mut::<RuntimeState>().bus else {
        return Vec::new();
    };
    bus::drain(id)
        .into_iter()
        .map(|(topic, frame)| (topic, frame.offset, frame.len))
        .collect()
}

/// `op_bus_release` — release a drained frame now instead of at the next drain.
#[op2(fast)]
pub(crate) fn op_bus_release(state: &mut OpState, offset: u32, len: u32) -> bool {
    match state.borrow_mut::<RuntimeState>().bus {
        Some(id) => bus::release(id, Frame { offset, len }),
        None => false,
    }
}

/// `op_bus_stats` — `[published, dropped, freeBlocks]` for the whole segment.
#[op2]
#[serde]
pub(crate) fn op_bus_stats() -> (u64, u64, usize) {
    bus::stats().unwrap_or((0, 0, 0))
}

fn resolve_name(name: String) -> String {
    if !name.is_empty() {
        return name;
    }
    std::env::var("JSREX_BUS").unwrap_or_else(|_| "default".to_string())
}

fn member(state: &mut OpState) -> Result<MemberId, io::Error> {
    state
        .borrow::<RuntimeState>()
        .bus
        .ok_or_else(|| io::Error::other("rt:bus: call op_bus_join first"))
}

fn lock() -> MutexGuard<'static, Option<v8::SharedRef<v8::BackingStore>>> {
    store().lock().unwrap_or_else(PoisonError::into_inner)
}
