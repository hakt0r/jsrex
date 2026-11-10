//! The `rt:tokenize` native module.
//!
//! The op bodies are the same `rt-tokenize` calls `rt-core` used to wrap; the
//! only difference is the boundary: tagged [`Arg`]s in, JSON or an error string
//! out. The JS surface and every `op_core_tokenize_*` name are unchanged, so an
//! installation without this module fails in `core.op` exactly like any unknown
//! op.

use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

use crate::{close, encode, open};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

unsafe extern "C" fn tokenize_open(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    match open(args.str(0)) {
        Ok(handle) => out.u32(handle),
        Err(error) => out.error(&error),
    }
}

unsafe extern "C" fn tokenize_encode(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    match encode(args.u32(0), args.str(1), args.u32(2)) {
        Ok(reply) => json(&mut out, &reply),
        Err(error) => out.error(&error),
    }
}

unsafe extern "C" fn tokenize_close(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    out.boolean(close(args.u32(0)));
}

fn json<T: serde::Serialize>(out: &mut Ret, value: &T) {
    match serde_json::to_string(value) {
        Ok(text) => out.json(&text),
        Err(error) => out.error(&error.to_string()),
    }
}

static OPS: [OpDesc; 3] = [
    OpDesc::slow(Bytes::from_slice(b"op_core_tokenize_open"), tokenize_open),
    OpDesc::slow(
        Bytes::from_slice(b"op_core_tokenize_encode"),
        tokenize_encode,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_core_tokenize_close"), tokenize_close),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:tokenize"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use rt_plugin::abi::{KIND_BOOL, KIND_ERROR, KIND_STR, KIND_U32};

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

    fn string_arg(value: &'static [u8]) -> Arg {
        Arg {
            kind: KIND_STR,
            num: 0.0,
            wide: 0,
            bytes: Bytes::from_slice(value),
        }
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
    fn open_returns_an_error_for_a_missing_file() {
        let out = call(tokenize_open, &[string_arg(b"/nope/tokenizer.json")]);
        assert_eq!(out.kind, KIND_ERROR);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert!(unsafe { out.bytes.as_str() }
            .starts_with("cannot load tokenizer /nope/tokenizer.json: "));
    }

    #[test]
    fn encode_returns_an_error_for_an_unknown_handle() {
        let out = call(
            tokenize_encode,
            &[u32_arg(u32::MAX), string_arg(b"x"), u32_arg(0)],
        );
        assert_eq!(out.kind, KIND_ERROR);
        assert_eq!(
            // SAFETY: the returned bytes are alive for the duration of the test.
            unsafe { out.bytes.as_str() },
            "no open tokenizer 4294967295"
        );
    }

    #[test]
    fn close_reports_a_boolean() {
        let out = call(tokenize_close, &[u32_arg(u32::MAX)]);
        assert_eq!(out.kind, KIND_BOOL);
        assert_eq!(out.num, 0.0);
    }

    #[test]
    fn the_table_declares_exactly_three_ops() {
        assert_eq!(OPS.len(), 3);
        // SAFETY: the op table is static and outlives every reader.
        let names: Vec<&str> = OPS.iter().map(|op| unsafe { op.name.as_str() }).collect();
        assert_eq!(
            names,
            [
                "op_core_tokenize_open",
                "op_core_tokenize_encode",
                "op_core_tokenize_close",
            ]
        );
        // SAFETY: the op table is static and outlives every reader.
        assert_eq!(unsafe { jsrex_plugin_v1.specifier.as_str() }, "rt:tokenize");
    }
}
