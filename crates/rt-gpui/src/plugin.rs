//! The `rt:gpui` native module table and its op bodies.
//!
//! Ops decode tagged [`Arg`]s, hand the work to [`crate::app`], and write a
//! tagged [`Out`]. A failed call becomes [`Ret::error`], which the JS side turns
//! into a throw; nothing here panics.

use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

use crate::app;
use crate::scene::{parse_scene, parse_window_options};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

unsafe extern "C" fn gpui_available(_args: *const Arg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    out.boolean(app::display_available());
}

unsafe extern "C" fn gpui_open(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    number(&mut out, open(args.json(0)));
}

unsafe extern "C" fn gpui_render(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, render(args.u32(0), args.json(1)));
}

unsafe extern "C" fn gpui_title(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, title(args.u32(0), args.str(1)));
}

unsafe extern "C" fn gpui_events(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    text(&mut out, events(args.u32(0)));
}

unsafe extern "C" fn gpui_close(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    unit(&mut out, app::close(args.u32(0)));
}

unsafe extern "C" fn gpui_quit(_args: *const Arg, _count: usize, out: *mut Out) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    unit(&mut out, app::quit());
}

fn open(json: &str) -> Result<u32, String> {
    let options = parse_window_options(json)?;
    app::open(options)
}

fn render(id: u32, json: &str) -> Result<(), String> {
    let scene = parse_scene(json)?;
    app::render(id, scene)
}

fn title(id: u32, title: &str) -> Result<(), String> {
    app::title(id, title.to_owned())
}

fn events(id: u32) -> Result<String, String> {
    let values: Vec<_> = app::drain_events(id)
        .iter()
        .map(|event| event.to_value())
        .collect();
    serde_json::to_string(&values).map_err(|error| error.to_string())
}

fn text(out: &mut Ret, result: Result<String, String>) {
    match result {
        Ok(value) => out.string(&value),
        Err(error) => out.error(&error),
    }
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

static OPS: [OpDesc; 7] = [
    OpDesc::slow(Bytes::from_slice(b"op_gpui_available"), gpui_available),
    OpDesc::slow(Bytes::from_slice(b"op_gpui_open"), gpui_open),
    OpDesc::slow(Bytes::from_slice(b"op_gpui_render"), gpui_render),
    OpDesc::slow(Bytes::from_slice(b"op_gpui_title"), gpui_title),
    OpDesc::slow(Bytes::from_slice(b"op_gpui_events"), gpui_events),
    OpDesc::slow(Bytes::from_slice(b"op_gpui_close"), gpui_close),
    OpDesc::slow(Bytes::from_slice(b"op_gpui_quit"), gpui_quit),
];

#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:gpui"),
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
        let names: Vec<&[u8]> = OPS
            .iter()
            // SAFETY: each name points at a static literal that outlives the test.
            .map(|op| unsafe { op.name.as_slice() })
            .collect();
        assert_eq!(
            names,
            vec![
                b"op_gpui_available".as_slice(),
                b"op_gpui_open",
                b"op_gpui_render",
                b"op_gpui_title",
                b"op_gpui_events",
                b"op_gpui_close",
                b"op_gpui_quit",
            ]
        );
        assert_eq!(
            // SAFETY: the specifier is a static literal.
            unsafe { jsrex_plugin_v1.specifier.as_slice() },
            b"rt:gpui"
        );
    }

    #[test]
    fn malformed_input_errors_without_touching_a_display() {
        assert!(open("not json").is_err());
        assert!(render(1, r#"{"kind":"canvas"}"#).is_err());
    }

    #[test]
    fn events_serialize_as_a_json_array() {
        app::push_event(41, app::Event::Click { id: 2 });
        let json = events(41).expect("events");
        assert_eq!(json, r#"[{"type":"click","id":2}]"#);
    }
}
