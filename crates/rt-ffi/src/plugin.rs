//! The `rt:ffi` native module.
//!
//! The op bodies wrap the same [`Ffi`] registry `rt-core` used to own. State
//! lives in a thread-local because the runtime drives ops on its own thread and
//! one runtime per thread is the model; the handle table is created on first use.
//! Every op is a slow call: none of these has a u32-to-u32 shape.

use std::cell::RefCell;

use rt_plugin::abi::{Arg as AbiArg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

use crate::{Ffi, FfiValue};

use self::wire::{build_args, drain_json, ffi_value_json, parse_args};

mod wire;

const BUILD_ID: &str = env!("JREX_BUILD_ID");

const MAX_READ: u32 = 64 * 1024 * 1024;

thread_local! {
    static FFI: RefCell<Option<Ffi>> = const { RefCell::new(None) };
}

unsafe extern "C" fn ffi_dlopen(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(
        &mut out,
        with_ffi(|ffi| ffi.dlopen(args.str(0)).map_err(text)),
    );
}

unsafe extern "C" fn ffi_symbol(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(
        &mut out,
        with_ffi(|ffi| symbol(ffi, args.u32(0), args.str(1), args.str(2))),
    );
}

unsafe extern "C" fn ffi_call(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    value(
        &mut out,
        with_ffi(|ffi| invoke(ffi, args.u32(0), args.str(1))),
    );
}

unsafe extern "C" fn ffi_close(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_ffi(|ffi| ffi.close(args.u32(0)).map_err(text)),
    );
}

unsafe extern "C" fn ffi_read(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    bytes(
        &mut out,
        with_ffi(|ffi| read(ffi, args.u64(0), args.u32(1))),
    );
}

unsafe extern "C" fn ffi_write(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_ffi(|ffi| ffi.write_memory(args.u64(0), args.bytes(1)).map_err(text)),
    );
}

unsafe extern "C" fn ffi_call_ptr(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    value(
        &mut out,
        with_ffi(|ffi| call_ptr(ffi, args.u32(0), args.u64(1), args.str(2), args.str(3))),
    );
}

unsafe extern "C" fn ffi_callback(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    string(
        &mut out,
        with_ffi(|ffi| callback(ffi, args.str(0)).map(|handle| handle.to_string())),
    );
}

unsafe extern "C" fn ffi_drain_callbacks(_args: *const AbiArg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    let calls = with_ffi(|ffi| Ok(ffi.drain_callbacks())).unwrap_or_default();
    out.string(&drain_json(&calls));
}

unsafe extern "C" fn ffi_release_callback(args: *const AbiArg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(
        &mut out,
        with_ffi(|ffi| ffi.release_callback(args.u64(0)).map_err(text)),
    );
}

fn with_ffi<T>(call: impl FnOnce(&mut Ffi) -> Result<T, String>) -> Result<T, String> {
    FFI.with(|cell| call(cell.borrow_mut().get_or_insert_with(Ffi::new)))
}

fn text(error: crate::Error) -> String {
    error.to_string()
}

fn symbol(ffi: &mut Ffi, lib: u32, name: &str, signature: &str) -> Result<u32, String> {
    let signature = signature.parse().map_err(text)?;
    ffi.symbol(lib, name, signature).map_err(text)
}

fn invoke(ffi: &mut Ffi, symbol: u32, args_json: &str) -> Result<FfiValue, String> {
    let parsed = parse_args(args_json)?;
    let args = build_args(&parsed, ffi)?;
    ffi.invoke(symbol, &args).map_err(text)
}

fn call_ptr(
    ffi: &mut Ffi,
    lib: u32,
    handle: u64,
    signature: &str,
    args_json: &str,
) -> Result<FfiValue, String> {
    let parsed = parse_args(args_json)?;
    let args = build_args(&parsed, ffi)?;
    let signature = signature.parse().map_err(text)?;
    ffi.call_at(lib, handle, signature, &args).map_err(text)
}

fn callback(ffi: &mut Ffi, signature: &str) -> Result<u64, String> {
    let signature = signature.parse().map_err(text)?;
    ffi.callback(signature).map_err(text)
}

fn read(ffi: &Ffi, handle: u64, len: u32) -> Result<Vec<u8>, String> {
    if len > MAX_READ {
        return Err(format!(
            "ffi read: {len} bytes exceeds the {MAX_READ}-byte cap"
        ));
    }
    ffi.read_memory(handle, len as usize).map_err(text)
}

fn number(out: &mut Ret, result: Result<u32, String>) {
    match result {
        Ok(value) => out.u32(value),
        Err(error) => out.error(&error),
    }
}

fn unit(out: &mut Ret, result: Result<(), String>) {
    match result {
        Ok(()) => out.unit(),
        Err(error) => out.error(&error),
    }
}

fn string(out: &mut Ret, result: Result<String, String>) {
    match result {
        Ok(value) => out.string(&value),
        Err(error) => out.error(&error),
    }
}

fn bytes(out: &mut Ret, result: Result<Vec<u8>, String>) {
    match result {
        Ok(value) => out.bytes(&value),
        Err(error) => out.error(&error),
    }
}

fn value(out: &mut Ret, result: Result<FfiValue, String>) {
    match result {
        Ok(value) => out.json(&ffi_value_json(value)),
        Err(error) => out.error(&error),
    }
}

static OPS: [OpDesc; 10] = [
    OpDesc::slow(Bytes::from_slice(b"op_ffi_dlopen"), ffi_dlopen),
    OpDesc::slow(Bytes::from_slice(b"op_ffi_symbol"), ffi_symbol),
    OpDesc::slow(Bytes::from_slice(b"op_ffi_call"), ffi_call),
    OpDesc::slow(Bytes::from_slice(b"op_ffi_close"), ffi_close),
    OpDesc::slow(Bytes::from_slice(b"op_ffi_read"), ffi_read),
    OpDesc::slow(Bytes::from_slice(b"op_ffi_write"), ffi_write),
    OpDesc::slow(Bytes::from_slice(b"op_ffi_call_ptr"), ffi_call_ptr),
    OpDesc::slow(Bytes::from_slice(b"op_ffi_callback"), ffi_callback),
    OpDesc::slow(
        Bytes::from_slice(b"op_ffi_drain_callbacks"),
        ffi_drain_callbacks,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_ffi_release_callback"),
        ffi_release_callback,
    ),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:ffi"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use rt_plugin::{KIND_ERROR, KIND_JSON, KIND_U32};

    fn call(func: unsafe extern "C" fn(*const AbiArg, usize, *mut Out), args: &[AbiArg]) -> Out {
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

    fn string_arg(value: &'static [u8]) -> AbiArg {
        AbiArg {
            kind: rt_plugin::KIND_STR,
            num: 0.0,
            wide: 0,
            bytes: Bytes::from_slice(value),
        }
    }

    fn number_arg(value: u32) -> AbiArg {
        AbiArg {
            kind: KIND_U32,
            num: value as f64,
            wide: 0,
            bytes: Bytes::EMPTY,
        }
    }

    #[test]
    fn op_table_is_frozen() {
        let names: Vec<&str> = OPS
            .iter()
            // SAFETY: the op table is static and outlives every reader.
            .map(|desc| unsafe { desc.name.as_str() })
            .collect();
        assert_eq!(
            names,
            [
                "op_ffi_dlopen",
                "op_ffi_symbol",
                "op_ffi_call",
                "op_ffi_close",
                "op_ffi_read",
                "op_ffi_write",
                "op_ffi_call_ptr",
                "op_ffi_callback",
                "op_ffi_drain_callbacks",
                "op_ffi_release_callback",
            ]
        );
        // SAFETY: the op table is static and outlives every reader.
        assert_eq!(unsafe { jsrex_plugin_v1.specifier.as_str() }, "rt:ffi");
    }

    #[test]
    fn strlen_round_trips_through_the_ops() {
        let Some(path) = crate::probe_libc() else {
            return;
        };
        let lib = call(ffi_dlopen, &[string_arg(path.as_bytes())]);
        assert_eq!(lib.kind, KIND_U32);
        let lib = lib.num as u32;

        let sym = call(
            ffi_symbol,
            &[
                number_arg(lib),
                string_arg(b"strlen"),
                string_arg(b"i64(str)"),
            ],
        );
        assert_eq!(sym.kind, KIND_U32);
        let sym = sym.num as u32;

        let out = call(
            ffi_call,
            &[number_arg(sym), string_arg(br#"[{"t":"str","v":"hello"}]"#)],
        );
        assert_eq!(out.kind, KIND_JSON);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert_eq!(unsafe { out.bytes.as_str() }, r#"{"t":"i64","v":"5"}"#);

        let closed = call(ffi_close, &[number_arg(lib)]);
        assert_eq!(closed.kind, rt_plugin::KIND_UNIT);
    }

    #[test]
    fn an_unknown_library_is_an_error() {
        let out = call(ffi_close, &[number_arg(99)]);
        assert_eq!(out.kind, KIND_ERROR);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert!(unsafe { out.bytes.as_str() }.contains("99"));
    }

    #[test]
    fn drain_with_no_callbacks_is_an_empty_array() {
        let out = call(ffi_drain_callbacks, &[]);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert_eq!(unsafe { out.bytes.as_str() }, "[]");
        assert_eq!(out.kind, rt_plugin::KIND_STR);
    }
}
