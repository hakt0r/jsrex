use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

use crate::app;

const BUILD_ID: &str = env!("JREX_BUILD_ID");

unsafe extern "C" fn gfx_available(_args: *const Arg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    out.boolean(app::display_available());
}

unsafe extern "C" fn gfx_open(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, app::open(args.json(0)));
}

unsafe extern "C" fn gfx_close(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, app::close(args.u32(0)));
}

unsafe extern "C" fn gfx_quit(_args: *const Arg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    reply_unit(&mut out, app::quit());
}

unsafe extern "C" fn gfx_set_fullscreen(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        app::set_fullscreen(args.u32(0), args.bool(1)),
    );
}

unsafe extern "C" fn gfx_mesh_create(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, app::mesh_create(args.u32(0), args.bytes(1)));
}

unsafe extern "C" fn gfx_mesh_destroy(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        app::mesh_destroy(args.u32(0), args.u32(1)),
    );
}

unsafe extern "C" fn gfx_submit(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, app::submit(args.u32(0), args.bytes(1)));
}

unsafe extern "C" fn gfx_input(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_text(&mut out, app::input_json(args.u32(0)));
}

unsafe extern "C" fn gfx_info(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_text(&mut out, app::info_json(args.u32(0)));
}

fn reply_unit(out: &mut Ret, result: Result<(), String>) {
    match result {
        Ok(()) => out.unit(),
        Err(error) => out.error(&error),
    }
}

fn reply_u32(out: &mut Ret, result: Result<u32, String>) {
    match result {
        Ok(value) => out.u32(value),
        Err(error) => out.error(&error),
    }
}

fn reply_text(out: &mut Ret, result: Result<String, String>) {
    match result {
        Ok(value) => out.json(&value),
        Err(error) => out.error(&error),
    }
}

static OPS: [OpDesc; 10] = [
    OpDesc::slow(Bytes::from_slice(b"op_gfx_available"), gfx_available),
    OpDesc::slow(Bytes::from_slice(b"op_gfx_open"), gfx_open),
    OpDesc::slow(Bytes::from_slice(b"op_gfx_close"), gfx_close),
    OpDesc::slow(Bytes::from_slice(b"op_gfx_quit"), gfx_quit),
    OpDesc::slow(
        Bytes::from_slice(b"op_gfx_set_fullscreen"),
        gfx_set_fullscreen,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gfx_mesh_create"),
        gfx_mesh_create,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gfx_mesh_destroy"),
        gfx_mesh_destroy,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_gfx_submit"), gfx_submit),
    OpDesc::slow(Bytes::from_slice(b"op_gfx_input"), gfx_input),
    OpDesc::slow(Bytes::from_slice(b"op_gfx_info"), gfx_info),
];

#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:gfx"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_names_every_op() {
        let names: Vec<Vec<u8>> = OPS
            .iter()
            // SAFETY: each name points at a static literal that outlives the test.
            .map(|op| unsafe { op.name.as_slice() }.to_vec())
            .collect();
        let expected: Vec<&[u8]> = vec![
            b"op_gfx_available",
            b"op_gfx_open",
            b"op_gfx_close",
            b"op_gfx_quit",
            b"op_gfx_set_fullscreen",
            b"op_gfx_mesh_create",
            b"op_gfx_mesh_destroy",
            b"op_gfx_submit",
            b"op_gfx_input",
            b"op_gfx_info",
        ];
        assert_eq!(names, expected);
        // SAFETY: the specifier is a static literal.
        assert_eq!(unsafe { jsrex_plugin_v1.specifier.as_slice() }, b"rt:gfx");
        assert_eq!(jsrex_plugin_v1.op_count, 10);
        assert_eq!(jsrex_plugin_v1.abi, ABI_VERSION);
    }
}
