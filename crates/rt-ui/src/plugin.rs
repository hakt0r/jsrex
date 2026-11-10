//! The `rt:ui` native module: SSR and packaging only.
//!
//! The webview lives in the separate `rt:ui/webview` module so a runtime that
//! only needs the pure-JS surface never links GTK or WebKitGTK.

use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

use crate::ssr::{render_to_string, VNode};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

unsafe extern "C" fn ui_ssr(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    text(&mut out, render(args.json(0)));
}

unsafe extern "C" fn pack(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    out.error(&pack_error(args.str(0)));
}

fn render(json: &str) -> Result<String, String> {
    let node: VNode = serde_json::from_str(json).map_err(|error| error.to_string())?;
    Ok(render_to_string(&node))
}

fn pack_error(entry: &str) -> String {
    format!(
        "rt:ui: op_ui_pack is not supported at runtime (entry {entry}); \
         packaging happens at build time — build a release binary with embedded assets"
    )
}

fn text(out: &mut Ret, result: Result<String, String>) {
    match result {
        Ok(value) => out.string(&value),
        Err(error) => out.error(&error),
    }
}

static OPS: [OpDesc; 2] = [
    OpDesc::slow(Bytes::from_slice(b"op_ui_ssr"), ui_ssr),
    OpDesc::slow(Bytes::from_slice(b"op_ui_pack"), pack),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:ui"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};
