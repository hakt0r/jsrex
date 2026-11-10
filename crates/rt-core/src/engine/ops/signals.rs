use std::ffi::OsString;
use std::io;

use deno_core::{op2, v8, OpState};
use rt_bus::{self as bus, Frame};
use rt_os::ProcState;
use rt_ring::BufRef;
use rt_signals::shared::SharedValue;
use rt_signals::CellId;

use super::super::{BufRefArg, RuntimeState};

/// `op_sig_drain` — drain the update buffer once and return the whole batch as
/// `[{ cell, version }, …]`. JS applies it inside a single `batch()`.
///
/// Shared signals are mirrored in first: this is the runtime's once-per-tick
/// re-read of the process-wide registry, so a cross-thread write lands in the
/// same batch as every native source update (`contracts.md` §4).
#[op2]
#[serde]
pub(crate) fn op_sig_drain(state: &mut OpState) -> Vec<(CellId, u64)> {
    let updates = {
        let rt = state.borrow_mut::<RuntimeState>();
        rt_signals::shared::sync(&mut rt.shared, &mut rt.signals);
        rt.signals.drain()
    };
    updates.into_iter().map(|u| (u.cell, u.version)).collect()
}

/// `op_sig_shared_open` — join (or create) the process-wide shared signal
/// `name`, bind a local mirror cell, and subscribe this runtime's tick to it.
///
/// Returns the local cell id; its current typed value is read with
/// [`op_sig_cell_fetch`]. The `is_bool` flag seeds the cell's kind only when this
/// runtime is the first to open `name`; a later opener adopts the existing kind,
/// which `sharedSignal` recovers from the fetch result.
#[op2(fast)]
pub(crate) fn op_sig_shared_open(
    state: &mut OpState,
    #[string] name: String,
    initial: f64,
    is_bool: bool,
) -> u32 {
    let seed = shared_value(initial, is_bool);
    let rt = state.borrow_mut::<RuntimeState>();
    rt_signals::shared::open(&mut rt.shared, &mut rt.signals, &name, seed)
}

/// `op_sig_shared_write` — store `value` under the shared signal `name` for
/// every runtime of this process. Errors if nothing is open under `name`.
#[op2(fast)]
pub(crate) fn op_sig_shared_write(
    #[string] name: String,
    value: f64,
    is_bool: bool,
) -> Result<(), io::Error> {
    write_shared(&name, shared_value(value, is_bool))
}

/// `op_sig_shared_open_bytes` — join (or create) a shared signal whose value is
/// a byte sequence. The bytes are copied **once** into the bus segment and the
/// registry carries only the frame; a later opener adopts the existing frame
/// without allocating another. `initial` defaults to the empty string.
#[op2(fast)]
pub(crate) fn op_sig_shared_open_bytes(
    state: &mut OpState,
    #[string] name: String,
    #[buffer] initial: &[u8],
) -> Result<u32, io::Error> {
    super::bus::ensure_open()?;
    let rt = state.borrow_mut::<RuntimeState>();
    rt_signals::shared::open_with(&mut rt.shared, &mut rt.signals, &name, || {
        let frame = bus::alloc_owned(initial)?;
        Ok(SharedValue::Frame {
            offset: frame.offset,
            len: frame.len,
        })
    })
}

/// `op_sig_shared_write_bytes` — store a byte sequence under the shared signal
/// `name` for every runtime of this process. The previous frame is released
/// once the new one is installed. Errors if nothing is open under `name`.
#[op2(fast)]
pub(crate) fn op_sig_shared_write_bytes(
    #[string] name: String,
    #[buffer] value: &[u8],
) -> Result<(), io::Error> {
    super::bus::ensure_open()?;
    let frame = bus::alloc_owned(value)?;
    let seed = SharedValue::Frame {
        offset: frame.offset,
        len: frame.len,
    };
    match rt_signals::shared::replace(&name, seed) {
        Some(SharedValue::Frame { offset, len }) => {
            bus::release_owned(Frame { offset, len });
            Ok(())
        }
        Some(_) => Ok(()),
        None => {
            bus::release_owned(frame);
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("rt-core: no shared signal named {name:?}"),
            ))
        }
    }
}

fn write_shared(name: &str, value: SharedValue) -> Result<(), io::Error> {
    match rt_signals::shared::write(name, value) {
        Some(_) => Ok(()),
        None => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("rt-core: no shared signal named {name:?}"),
        )),
    }
}

fn shared_value(value: f64, is_bool: bool) -> SharedValue {
    if is_bool {
        SharedValue::Bool(value != 0.0)
    } else {
        SharedValue::Number(value)
    }
}

/// `op_sig_cell_read` — cheap read of a native numeric cell's current value.
///
/// Numeric cells are read straight from memory with no further op. Ring result
/// cells hold an `f64`; the OS/io watchers allocate `u64` counters, so those are
/// widened here. Rich payloads (e.g. `fileSignal`'s bytes) are fetched lazily
/// elsewhere, only when their version moves.
#[op2(fast)]
pub(crate) fn op_sig_cell_read(state: &mut OpState, cell: u32) -> f64 {
    let signals = &state.borrow::<RuntimeState>().signals;
    if let Some(v) = signals.get::<f64>(cell) {
        return *v;
    }
    if let Some(v) = signals.get::<u64>(cell) {
        return *v as f64;
    }
    if let Some(v) = signals.get::<i64>(cell) {
        return *v as f64;
    }
    if let Some(v) = signals.get::<u32>(cell) {
        return f64::from(*v);
    }
    if let Some(v) = signals.get::<i32>(cell) {
        return f64::from(*v);
    }
    if let Some(v) = signals.get::<bool>(cell) {
        return if *v { 1.0 } else { 0.0 };
    }
    f64::NAN
}

/// Whether a native cell holds a *rich* payload (anything but a numeric
/// primitive), so `__applyBatch` knows to use [`op_sig_cell_fetch`] rather than
/// the cheap numeric read. Probed once at `op_sig_watch` registration time.
#[op2(fast)]
pub(crate) fn op_sig_cell_rich(state: &mut OpState, cell: u32) -> bool {
    let signals = &state.borrow::<RuntimeState>().signals;
    let numeric = signals.get::<f64>(cell).is_some()
        || signals.get::<u64>(cell).is_some()
        || signals.get::<i64>(cell).is_some()
        || signals.get::<u32>(cell).is_some()
        || signals.get::<i32>(cell).is_some()
        || signals.get::<bool>(cell).is_some();
    if numeric {
        return false;
    }
    signals.get::<Option<BufRef>>(cell).is_some()
        || signals.get::<Option<OsString>>(cell).is_some()
        || signals.get::<ProcState>(cell).is_some()
        || signals.get::<SharedValue>(cell).is_some()
        || signals.get::<deno_core::serde_json::Value>(cell).is_some()
}

/// A rich cell payload, converted to the JS value the signal should carry.
///
/// A [`BufRef`] (`fileSignal`'s contents) is handed back as `{arena, offset,
/// len}` for JS to alias without a copy; a bus `Frame` becomes a `Uint8Array`
/// view over the segment; text as a `string` (`envSignal`); `ProcState` as
/// `null`/`{ pid }` (`procSignal`); and numeric cells as a number.
pub(crate) enum CellPayload {
    Null,
    Number(f64),
    Bool(bool),
    Ref(BufRefArg),
    Text(String),
    Json(deno_core::serde_json::Value),
    Frame(Frame),
}

impl CellPayload {
    fn into_v8<'s>(
        self,
        state: &mut OpState,
        scope: &mut v8::PinScope<'s, '_>,
    ) -> Result<v8::Local<'s, v8::Value>, io::Error> {
        match self {
            Self::Null => Ok(v8::null(scope).into()),
            Self::Number(value) => Ok(v8::Number::new(scope, value).into()),
            Self::Bool(value) => Ok(v8::Boolean::new(scope, value).into()),
            Self::Ref(value) => to_v8(scope, &value),
            Self::Text(value) => v8::String::new(scope, &value)
                .map(Into::into)
                .ok_or_else(|| io::Error::other("rt-core: could not build a string cell")),
            Self::Json(value) => to_v8(scope, &value),
            Self::Frame(frame) => frame_view(state, scope, frame).map(Into::into),
        }
    }
}

fn to_v8<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: &impl deno_core::serde::Serialize,
) -> Result<v8::Local<'s, v8::Value>, io::Error> {
    deno_core::serde_v8::to_v8(scope, value).map_err(|error| io::Error::other(error.to_string()))
}

fn frame_view<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    frame: Frame,
) -> Result<v8::Local<'s, v8::Uint8Array>, io::Error> {
    let arena = super::bus::arena(state, scope)?;
    let data: v8::Local<v8::Data> = arena.into();
    // SAFETY: V8 declares a `SharedArrayBuffer` overload of `Uint8Array::New`
    // but rusty_v8 binds only the `ArrayBuffer` one; both call
    // `NewJSTypedArray` with the same handle. The segment is leaked for the
    // process lifetime and the arena keeps the mapping alive.
    let buffer = unsafe { v8::Local::<v8::ArrayBuffer>::cast_unchecked(data) };
    v8::Uint8Array::new(scope, buffer, frame.offset as usize, frame.len as usize)
        .ok_or_else(|| io::Error::other("rt-core: could not create a byte view"))
}

pub(crate) fn proc_state_payload(state: ProcState) -> CellPayload {
    match state {
        ProcState::Running => CellPayload::Null,
        ProcState::Exited { pid } => {
            let mut map = deno_core::serde_json::Map::new();
            map.insert("pid".to_string(), deno_core::serde_json::Value::from(pid));
            CellPayload::Json(deno_core::serde_json::Value::Object(map))
        }
    }
}

/// `op_sig_cell_fetch` — read a *rich* cell's current payload as a JS value.
///
/// Cheap numeric cells are read with [`op_sig_cell_read`]; this is the lazy path
/// for cells that hold bytes, text or a state object, used only when their
/// version moves. A shared byte signal yields a `Uint8Array` view over the bus
/// segment — the bytes are never copied on this path.
#[op2]
pub(crate) fn op_sig_cell_fetch<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    cell: u32,
) -> Result<v8::Local<'s, v8::Value>, io::Error> {
    let payload = {
        let signals = &state.borrow::<RuntimeState>().signals;
        read_payload(signals, cell)
    };
    payload.into_v8(state, scope)
}

fn read_payload(signals: &rt_signals::Signals, cell: u32) -> CellPayload {
    if let Some(v) = signals.get::<f64>(cell) {
        return CellPayload::Number(*v);
    }
    if let Some(v) = signals.get::<u64>(cell) {
        return CellPayload::Number(*v as f64);
    }
    if let Some(v) = signals.get::<i64>(cell) {
        return CellPayload::Number(*v as f64);
    }
    if let Some(v) = signals.get::<u32>(cell) {
        return CellPayload::Number(f64::from(*v));
    }
    if let Some(v) = signals.get::<i32>(cell) {
        return CellPayload::Number(f64::from(*v));
    }
    if let Some(v) = signals.get::<bool>(cell) {
        return CellPayload::Number(if *v { 1.0 } else { 0.0 });
    }
    if let Some(v) = signals.get::<Option<BufRef>>(cell) {
        return match v {
            Some(r) => CellPayload::Ref(BufRefArg::from(*r)),
            None => CellPayload::Null,
        };
    }
    if let Some(v) = signals.get::<Option<OsString>>(cell) {
        return match v {
            Some(text) => CellPayload::Text(text.to_string_lossy().into_owned()),
            None => CellPayload::Null,
        };
    }
    if let Some(v) = signals.get::<ProcState>(cell) {
        return proc_state_payload(*v);
    }
    if let Some(v) = signals.get::<SharedValue>(cell) {
        return match v {
            SharedValue::Number(n) => CellPayload::Number(*n),
            SharedValue::Bool(b) => CellPayload::Bool(*b),
            SharedValue::Frame { offset, len } => CellPayload::Frame(Frame {
                offset: *offset,
                len: *len,
            }),
        };
    }
    if let Some(v) = signals.get::<deno_core::serde_json::Value>(cell) {
        return CellPayload::Json(v.clone());
    }
    CellPayload::Null
}
