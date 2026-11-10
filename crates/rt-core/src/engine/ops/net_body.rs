use std::io;

use deno_core::op2;
use deno_core::v8;
use deno_core::OpState;

use super::super::super::wire::{file_info, Bytes};
use super::super::super::{BufRefArg, RuntimeState};
use super::{unknown_server, RequestBodyReply};

/// `op_net_request_pull` — one bounded slice of a streamed request body.
#[op2]
#[serde]
pub(crate) fn op_net_request_pull(
    state: &mut OpState,
    server: u32,
    id: u32,
) -> Result<RequestBodyReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(net) = rt.servers.get_mut(&server) else {
        return Err(unknown_server(server));
    };
    let pull = net.request_pull(id);
    Ok(RequestBodyReply {
        chunks: pull.chunks.into_iter().map(Bytes).collect(),
        done: pull.done,
        cancelled: pull.cancelled,
    })
}

/// `op_net_request_cancel` — cancel a streamed request body and free its state.
#[op2(fast)]
pub(crate) fn op_net_request_cancel(state: &mut OpState, server: u32, id: u32) {
    if let Some(net) = state.borrow_mut::<RuntimeState>().servers.get_mut(&server) {
        net.request_cancel(id);
    }
}

/// `op_net_body_register` — register a JS-owned buffer as a zero-copy body.
///
/// Accepts a `Uint8Array` (or other `ArrayBufferView`), an `ArrayBuffer`, or a
/// `SharedArrayBuffer`; returns a `BufRef` naming its backing memory, registered
/// as an **external arena**. The buffer is pinned with a `v8::Global` until the
/// send that reads it completes, so JS may not detach it in the meantime (a
/// detached buffer is rejected).
#[op2]
#[serde]
pub(crate) fn op_net_body_register<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::Value>,
) -> Result<BufRefArg, io::Error> {
    let (ptr, len) = buffer_ptr_len(value)?;
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let arena = rt.reactor.register_external(ptr, len);
    rt.http_pinned.insert(arena, v8::Global::new(scope, value));
    Ok(BufRefArg {
        arena,
        offset: 0,
        len: len as u32,
    })
}

/// `op_net_file_info` — `stat` a path for `file()` (size + content-type guess).
#[op2]
#[serde]
pub(crate) fn op_net_file_info(#[string] path: String) -> Result<FileInfoReply, io::Error> {
    if !std::path::Path::new(&path).exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("rt:net: no such file {path}"),
        ));
    }
    let (size, ct) = file_info(&path);
    Ok(FileInfoReply {
        size,
        content_type: ct.map(|s| s.to_string()),
    })
}

/// The backing-store pointer + length of a JS buffer value.
pub(crate) fn buffer_ptr_len<'s>(
    value: v8::Local<'s, v8::Value>,
) -> Result<(*const u8, usize), io::Error> {
    let bad = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:net: body must be a Uint8Array, ArrayBuffer or SharedArrayBuffer",
        )
    };
    if value.is_array_buffer() {
        let ab: v8::Local<v8::ArrayBuffer> = value.try_into().map_err(|_| bad())?;
        if ab.was_detached() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:net: body ArrayBuffer is detached",
            ));
        }
        let ptr = ab
            .data()
            .map(|p| p.as_ptr() as *const u8)
            .unwrap_or(std::ptr::null());
        Ok((ptr, ab.byte_length()))
    } else if value.is_shared_array_buffer() {
        let sab: v8::Local<v8::SharedArrayBuffer> = value.try_into().map_err(|_| bad())?;
        let store = sab.get_backing_store();
        let ptr = store
            .data()
            .map(|p| p.as_ptr() as *const u8)
            .unwrap_or(std::ptr::null());
        Ok((ptr, sab.byte_length()))
    } else if value.is_array_buffer_view() {
        let view: v8::Local<v8::ArrayBufferView> = value.try_into().map_err(|_| bad())?;
        Ok((view.data() as *const u8, view.byte_length()))
    } else {
        Err(bad())
    }
}

/// `op_net_file_info` — a file body's size + content-type guess (for `file()`).
#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct FileInfoReply {
    size: u64,
    #[serde(rename = "type")]
    content_type: Option<String>,
}
