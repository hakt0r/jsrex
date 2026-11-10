//! The reference module: four ops that exercise every ABI path.
//!
//! It ships with the release so a fresh runtime always has one module to load,
//! and it is the fixture the loader and bridge tests use.

use std::cell::Cell;
use std::ffi::c_void;
use std::time::Duration;

use rt_plugin::abi::{
    Arg, Args, Bytes, HostHandle, HostV1, OpDesc, Out, PluginV1, Ret, ABI_VERSION,
    FAST_U32_F64_F64, FAST_U32_U32, KIND_U32,
};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

thread_local! {
    static CALLS: Cell<u64> = const { Cell::new(0) };
    static HOST: Cell<HostHandle> = const { Cell::new(HostHandle::new(std::ptr::null())) };
}

unsafe extern "C" fn init(host: *const HostV1) {
    HOST.with(|cell| cell.set(HostHandle::new(host)));
}

/// A deferred op: the work happens on its own thread and completes the host
/// task, so the runtime keeps ticking while it runs.
unsafe extern "C" fn delay(args: *const Arg, count: usize, task: u64) {
    // SAFETY: the caller supplies `count` valid args.
    let args = unsafe { Args::new(args, count) };
    let ms = args.u32(0);
    let host = HOST.with(Cell::get);
    let instance = host.instance();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(u64::from(ms)));
        let out = Out {
            kind: KIND_U32,
            num: f64::from(ms),
            wide: 0,
            bytes: Bytes::EMPTY,
        };
        host.complete(instance, task, &out);
    });
}

unsafe extern "C" fn add(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    out.u32(args.u32(0).wrapping_add(args.u32(1)));
}

unsafe extern "C" fn scale(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    out.f64(args.u32(0) as f64 * args.f64(1));
}

unsafe extern "C" fn add_fast(_this: *const c_void, left: i32, right: i32) -> u32 {
    (left as u32).wrapping_add(right as u32)
}

unsafe extern "C" fn scale_fast(_this: *const c_void, value: i32, factor: f64) -> f64 {
    value as f64 * factor
}

unsafe extern "C" fn greeting(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    let name = args.str(0);
    if name.is_empty() {
        out.error("a name is required");
        return;
    }
    out.string(&format!("hello, {name}"));
}

unsafe extern "C" fn calls(_args: *const Arg, _count: usize, out: *mut Out) {
    let count = CALLS.with(|cell| {
        let next = cell.get() + 1;
        cell.set(next);
        next
    });
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    out.u32(count as u32);
}

unsafe extern "C" fn json(_args: *const Arg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    out.json(r#"{"ok":true,"ops":["add","scale","greeting","calls","json","echo"]}"#);
}

unsafe extern "C" fn echo(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    out.bytes_ref(args.raw_bytes(0));
}

static OPS: [OpDesc; 7] = [
    OpDesc::with_fast(
        Bytes::from_slice(b"op_demo_add"),
        add,
        add_fast as *const (),
        FAST_U32_U32,
    ),
    OpDesc::with_fast(
        Bytes::from_slice(b"op_demo_scale"),
        scale,
        scale_fast as *const (),
        FAST_U32_F64_F64,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_demo_greeting"), greeting),
    OpDesc::slow(Bytes::from_slice(b"op_demo_calls"), calls),
    OpDesc::slow(Bytes::from_slice(b"op_demo_json"), json),
    OpDesc::slow(Bytes::from_slice(b"op_demo_echo"), echo),
    OpDesc::deferred(Bytes::from_slice(b"op_demo_delay"), delay),
];

#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:demo"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: Some(init),
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use rt_plugin::abi::{KIND_STR, KIND_U32};

    fn call(func: unsafe extern "C" fn(*const Arg, usize, *mut Out), args: &[Arg]) -> Out {
        let mut out = Out {
            kind: rt_plugin::KIND_UNIT,
            num: 0.0,
            wide: 0,
            bytes: Bytes::EMPTY,
        };
        // SAFETY: the test passes live args and a writable `out`.
        unsafe { func(args.as_ptr(), args.len(), &mut out) };
        out
    }

    fn u32_arg(value: u32) -> Arg {
        Arg {
            kind: KIND_U32,
            num: value as f64,
            wide: 0,
            bytes: Bytes::EMPTY,
        }
    }

    #[test]
    fn add_sums_two_numbers() {
        let out = call(add, &[u32_arg(2), u32_arg(40)]);
        assert_eq!(out.kind, KIND_U32);
        assert_eq!(out.num, 42.0);
    }

    #[test]
    fn greeting_returns_a_string() {
        let name = Bytes::from_slice(b"world");
        let out = call(
            greeting,
            &[Arg {
                kind: KIND_STR,
                num: 0.0,
                wide: 0,
                bytes: name,
            }],
        );
        assert_eq!(out.kind, KIND_STR);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert_eq!(unsafe { out.bytes.as_str() }, "hello, world");
    }

    #[test]
    fn greeting_rejects_an_empty_name() {
        let out = call(greeting, &[]);
        assert_eq!(out.kind, rt_plugin::KIND_ERROR);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert_eq!(unsafe { out.bytes.as_str() }, "a name is required");
    }

    #[test]
    fn calls_counts_per_thread() {
        let first = call(calls, &[]).num;
        let second = call(calls, &[]).num;
        assert_eq!(second, first + 1.0);
    }
}
