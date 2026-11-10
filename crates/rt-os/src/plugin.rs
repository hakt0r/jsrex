//! The `rt:desktop` native module.
//!
//! The four op bodies are the same `rt-os` desktop calls `rt-core` used to wrap;
//! only the boundary differs: tagged [`Arg`]s in, a string or unit out, and every
//! [`io::Error`] surfaced as [`Ret::error`] text. With the `desktop` feature off
//! the ops still exist and answer `Unsupported`, exactly like the compiled-in
//! versions, so `js/rt/desktop.js` is unchanged either way.

use std::io;

use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

use crate::desktop;

const BUILD_ID: &str = env!("JREX_BUILD_ID");

unsafe extern "C" fn clipboard_read(_args: *const Arg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    match desktop::read_text() {
        Ok(text) => out.string(&text),
        Err(error) => fail(&mut out, error),
    }
}

unsafe extern "C" fn clipboard_write(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, desktop::write_text(args.str(0)));
}

unsafe extern "C" fn desktop_open(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, desktop::open(args.str(0)));
}

unsafe extern "C" fn desktop_notify(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, desktop::notify(args.str(0), args.str(1)));
}

fn unit(out: &mut Ret, result: io::Result<()>) {
    match result {
        Ok(()) => out.unit(),
        Err(error) => fail(out, error),
    }
}

fn fail(out: &mut Ret, error: io::Error) {
    out.error(&error.to_string());
}

static OPS: [OpDesc; 4] = [
    OpDesc::slow(Bytes::from_slice(b"op_os_clipboard_read"), clipboard_read),
    OpDesc::slow(Bytes::from_slice(b"op_os_clipboard_write"), clipboard_write),
    OpDesc::slow(Bytes::from_slice(b"op_os_open"), desktop_open),
    OpDesc::slow(Bytes::from_slice(b"op_os_notify"), desktop_notify),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:desktop"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn op_names() -> Vec<String> {
        // SAFETY: `OPS` is a static array of descriptors.
        let ops = unsafe { std::slice::from_raw_parts(OPS.as_ptr(), OPS.len()) };
        ops.iter()
            // SAFETY: the op table is static and outlives every reader.
            .map(|op| unsafe { op.name.as_str() }.to_string())
            .collect()
    }

    #[test]
    fn exports_the_frozen_op_names() {
        assert_eq!(
            op_names(),
            [
                "op_os_clipboard_read",
                "op_os_clipboard_write",
                "op_os_open",
                "op_os_notify",
            ]
        );
    }

    #[test]
    fn specifier_and_count_match_the_table() {
        // SAFETY: the op table is static and outlives every reader.
        assert_eq!(unsafe { jsrex_plugin_v1.specifier.as_str() }, "rt:desktop");
        assert_eq!(jsrex_plugin_v1.abi, ABI_VERSION);
        assert_eq!(jsrex_plugin_v1.op_count, 4);
    }
}
