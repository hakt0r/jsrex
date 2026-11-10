//! The ABI a downloadable `rt:` module speaks.
//!
//! A module is a `cdylib` built from an engine-free crate. It must never link
//! `deno_core` or a JS engine: exactly one runtime owns the process's V8. The
//! module exports one [`PluginV1`] table; `rt-core` turns each [`OpDesc`] into
//! an op whose slow path hands over tagged [`Arg`]s and reads a tagged [`Out`].
//!
//! Buffers returned in [`Out`] point into the module's thread-local scratch and
//! are copied by the host before the next op call; a module must not free them
//! early.

/// The exported symbol. `libloading` looks it up as a plain static value.
pub const SYMBOL: &[u8] = b"jsrex_plugin_v1\0";

/// Bumped only for an incompatible layout. A module is pinned to the exact
/// runtime build anyway, so this is a guard against accidental mixing.
pub const ABI_VERSION: u32 = 3;

pub const KIND_UNIT: u32 = 0;
pub const KIND_BOOL: u32 = 1;
pub const KIND_U32: u32 = 2;
pub const KIND_F64: u32 = 3;
pub const KIND_STR: u32 = 4;
pub const KIND_BYTES: u32 = 5;
pub const KIND_JSON: u32 = 6;
pub const KIND_ERROR: u32 = 7;
pub const KIND_U64: u32 = 8;
/// A shared-memory region the module owns for the life of the process. `bytes`
/// points at it and `num` is unused; the host wraps it in a `SharedArrayBuffer`
/// without copying. This is how `rt:bus` hands its arena to JS.
pub const KIND_SHARED_BUFFER: u32 = 9;

/// A borrowed byte range. The owner keeps it alive for the duration of the call.
///
/// The host decodes an `ArrayBuffer`/`ArrayBufferView` argument by borrowing its
/// backing store directly, so a module reads the JS bytes with no copy — the
/// same contract as `#[op2] #[buffer]`. A module that returns [`KIND_BYTES`]
/// hands the host its own buffer, which the host copies once into a fresh
/// `Uint8Array` (identical cost to a native op returning a `Vec<u8>`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    pub ptr: *const u8,
    pub len: usize,
}

impl Bytes {
    pub const EMPTY: Bytes = Bytes {
        ptr: std::ptr::null(),
        len: 0,
    };

    pub const fn from_slice(bytes: &[u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        }
    }

    /// # Safety
    /// `self` must point at `len` initialised bytes that outlive `'a`.
    pub unsafe fn as_slice<'a>(&self) -> &'a [u8] {
        if self.ptr.is_null() || self.len == 0 {
            return &[];
        }
        // SAFETY: the caller promises `len` initialised bytes that outlive `'a`.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    /// # Safety
    /// Same contract as [`Bytes::as_slice`]; invalid UTF-8 is treated as empty.
    pub unsafe fn as_str<'a>(&self) -> &'a str {
        // SAFETY: same contract as `as_slice`.
        std::str::from_utf8(unsafe { self.as_slice() }).unwrap_or("")
    }
}

/// One JS argument, already decoded by the host.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Arg {
    pub kind: u32,
    pub num: f64,
    /// Lossless 64-bit payload. `num` is an `f64` and loses precision above
    /// 2^53, and rt-ffi passes raw pointers, so `u64` values travel here.
    pub wide: u64,
    pub bytes: Bytes,
}

/// The result of one module call.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Out {
    pub kind: u32,
    pub num: f64,
    /// Lossless 64-bit payload; see [`Arg::wide`].
    pub wide: u64,
    pub bytes: Bytes,
}

pub type OpFn = unsafe extern "C" fn(args: *const Arg, count: usize, out: *mut Out);

/// An op that finishes later. The module starts its own work (a thread, a
/// blocking pool) and calls [`HostV1::complete`] with the same `task` when it is
/// done; the host resolves the JS promise then. The runtime keeps running while
/// the task is outstanding, so this never blocks the event loop.
pub type AsyncOpFn = unsafe extern "C" fn(args: *const Arg, count: usize, task: u64);

/// Fast-call shapes a module may declare. The function pointer in `OpDesc` is
/// the V8 fast callback itself, so a hot module op takes the same path as a
/// compiled-in `#[op2(fast)]`.
pub const FAST_NONE: u32 = 0;
pub const FAST_U32_U32: u32 = 1;
pub const FAST_U32_F64_F64: u32 = 2;
pub const FAST_U32: u32 = 3;

#[repr(C)]
pub struct OpDesc {
    pub name: Bytes,
    pub func: OpFn,
    pub fast: *const (),
    pub fast_sig: u32,
    pub deferred: Option<AsyncOpFn>,
}

impl OpDesc {
    pub const fn slow(name: Bytes, func: OpFn) -> Self {
        Self {
            name,
            func,
            fast: std::ptr::null(),
            fast_sig: FAST_NONE,
            deferred: None,
        }
    }

    /// A deferred op. [`OpDesc::func`] is unused for it; the host calls
    /// `deferred` and waits for `complete`.
    pub const fn deferred(name: Bytes, func: AsyncOpFn) -> Self {
        Self {
            name,
            func: unused_op,
            fast: std::ptr::null(),
            fast_sig: FAST_NONE,
            deferred: Some(func),
        }
    }

    /// # Safety
    /// `fast` must point at a function whose C signature matches `fast_sig`.
    pub const fn with_fast(name: Bytes, func: OpFn, fast: *const (), fast_sig: u32) -> Self {
        Self {
            name,
            func,
            fast,
            fast_sig,
            deferred: None,
        }
    }
}

unsafe extern "C" fn unused_op(_args: *const Arg, _count: usize, _out: *mut Out) {}

// SAFETY: a plugin table is immutable static data. The pointers in it point at
// string literals and functions owned by the module, which outlive the table.
unsafe impl Sync for OpDesc {}

/// Host services a module may call during `init`.
#[repr(C)]
pub struct HostV1 {
    pub abi: u32,
    pub log: Option<unsafe extern "C" fn(level: u32, message: Bytes)>,
    /// Finish a deferred op. Callable from any thread; the host copies `out`
    /// before returning, so the module owns its buffers again immediately. The
    /// module passes the `instance` it captured on the op thread, because the
    /// worker thread has no thread-local runtime id of its own.
    pub complete: Option<unsafe extern "C" fn(instance: u64, task: u64, out: *const Out)>,
    /// The id of the runtime on this thread. Two runtimes on one thread are
    /// distinct ids, so a module keys per-runtime state by it instead of
    /// assuming one runtime per thread.
    pub instance: Option<unsafe extern "C" fn() -> u64>,
    /// Register this runtime's bus membership so the loop parks on arrivals
    /// instead of falling back to its idle timer.
    pub set_bus_member: Option<unsafe extern "C" fn(member: u64)>,
}

/// A module's handle to the host table, safe to carry onto a worker thread.
/// Deferred ops use it to call [`HostV1::complete`] when their work finishes.
#[derive(Clone, Copy)]
pub struct HostHandle(*const HostV1);

// SAFETY: the table is immutable static data owned by the host and outlives
// every module op, including the threads a module starts.
unsafe impl Send for HostHandle {}
unsafe impl Sync for HostHandle {}

impl HostHandle {
    pub const fn new(host: *const HostV1) -> Self {
        Self(host)
    }

    /// Finish a deferred op. The host copies `out` before returning.
    pub fn complete(self, instance: u64, task: u64, out: &Out) {
        // SAFETY: see the `Send`/`Sync` impl above.
        let host = unsafe { self.0.as_ref() };
        if let Some(complete) = host.and_then(|host| host.complete) {
            // SAFETY: `complete` is the host's callback and copies `out`.
            unsafe { complete(instance, task, out) }
        }
    }

    /// The owning runtime's id, captured on the op thread before work moves to
    /// a worker thread. `0` when the host exposes no instance service.
    pub fn instance(self) -> u64 {
        // SAFETY: see the `Send`/`Sync` impl above.
        let host = unsafe { self.0.as_ref() };
        host.and_then(|host| host.instance).map_or(0, |instance| {
            // SAFETY: `instance` is the host's callback.
            unsafe { instance() }
        })
    }
}

#[repr(C)]
pub struct PluginV1 {
    pub abi: u32,
    pub build_id: Bytes,
    pub specifier: Bytes,
    pub ops: *const OpDesc,
    pub op_count: usize,
    pub init: Option<unsafe extern "C" fn(host: *const HostV1)>,
    pub shutdown: Option<unsafe extern "C" fn()>,
}

// SAFETY: see `OpDesc`; the whole table is immutable and outlives every reader.
unsafe impl Sync for PluginV1 {}

mod args;

pub use args::{Args, Ret};
