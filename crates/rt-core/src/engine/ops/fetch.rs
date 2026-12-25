use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use deno_core::op2;
use deno_core::OpState;
use rt_net::{Chunk, FetchRequest};

use super::super::wire::{BodyBytes, Bytes};
use super::super::{BufRefArg, RuntimeState};

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct FetchArgs {
    #[serde(default)]
    url: String,
    #[serde(default)]
    method: String,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body: Option<BodyBytes>,
    /// Stream the body from this upload queue instead of `body`.
    #[serde(rename = "uploadId", default)]
    upload_id: Option<u32>,
    /// Present on a pull/cancel call: the id a start call returned.
    #[serde(rename = "streamId", default)]
    stream_id: Option<u64>,
    /// Override the per-request budget (default 30 s) for large uploads.
    #[serde(rename = "timeoutMs", default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    cancel: bool,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ChunkArg {
    #[serde(rename = "bodyRef")]
    pub(crate) body_ref: Option<BufRefArg>,
    pub(crate) body: Option<Bytes>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct FetchReply {
    /// Set by a start call: pull the body with this id.
    #[serde(rename = "streamId")]
    pub(crate) stream_id: Option<u64>,
    /// The URL the response was read from (the final URL on a redirect chain).
    pub(crate) url: String,
    pub(crate) status: u16,
    #[serde(rename = "statusText")]
    pub(crate) status_text: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) chunks: Vec<ChunkArg>,
    pub(crate) done: bool,
}

/// `op_net_fetch` — the native `fetch` behind `rt:net`. One call opens the
/// request and returns the head plus a stream id; each later call pulls one
/// drain's worth of body chunks for that id (CONTRACTS §4/§7). Body chunks are
/// zero-copy arena refs where the shape allows.
#[op2]
#[serde]
pub(crate) async fn op_net_fetch(
    state: Rc<RefCell<OpState>>,
    #[serde] args: FetchArgs,
) -> Result<FetchReply, io::Error> {
    if let Some(id) = args.stream_id {
        return pull_stream(id, args.cancel).await;
    }
    let reactor = {
        let state = state.borrow();
        Arc::clone(&state.borrow::<RuntimeState>().reactor)
    };
    let upload = args.upload_id;
    if let Some(id) = upload {
        rt_net::register_upload(id);
    }
    let request = request_from_parts(
        args.url,
        args.method,
        &args.headers,
        args.body.map(|b| b.0),
        upload,
        args.timeout_ms,
    );
    let url = request.url.clone();
    let started = match rt_net::start_stream(&reactor, &request).await {
        Ok(started) => started,
        Err(error) => {
            if let Some(id) = upload {
                rt_net::cancel_upload(id);
            }
            return Err(error);
        }
    };
    Ok(FetchReply {
        stream_id: Some(started.id),
        url,
        status: started.status,
        status_text: started.reason,
        headers: header_pairs(&started.headers),
        chunks: Vec::new(),
        done: false,
    })
}

/// `op_net_fetch_upload_register` — create a streamed request body queue
/// synchronously so the first chunk cannot race the async start op.
#[op2(fast)]
pub(crate) fn op_net_fetch_upload_register(id: u32) {
    rt_net::register_upload(id);
}

/// `op_net_fetch_upload` — append a chunk to a streamed request body, or end it.
#[op2(fast)]
pub(crate) fn op_net_fetch_upload(id: u32, #[buffer] chunk: &[u8], end: bool) {
    rt_net::push_upload(id, chunk.to_vec(), end);
}

/// `op_net_fetch_upload_cancel` — abort a streamed request body.
#[op2(fast)]
pub(crate) fn op_net_fetch_upload_cancel(id: u32) {
    rt_net::cancel_upload(id);
}

pub(crate) async fn pull_stream(id: u64, cancel: bool) -> Result<FetchReply, io::Error> {
    if cancel {
        rt_net::cancel_stream(id);
        return Ok(empty_reply());
    }
    let pulled = rt_net::pull_stream(id).await?;
    Ok(FetchReply {
        stream_id: None,
        url: String::new(),
        status: 0,
        status_text: String::new(),
        headers: Vec::new(),
        chunks: pulled.chunks.into_iter().map(to_chunk).collect(),
        done: pulled.done,
    })
}

pub(crate) fn to_chunk(chunk: Chunk) -> ChunkArg {
    match chunk {
        Chunk::Ref(r) => ChunkArg {
            body_ref: Some(BufRefArg::from(r)),
            body: None,
        },
        Chunk::Owned(bytes) => ChunkArg {
            body_ref: None,
            body: Some(Bytes(bytes)),
        },
    }
}

pub(crate) fn empty_reply() -> FetchReply {
    FetchReply {
        stream_id: None,
        url: String::new(),
        status: 0,
        status_text: String::new(),
        headers: Vec::new(),
        chunks: Vec::new(),
        done: false,
    }
}

pub(crate) fn request_from_parts(
    url: String,
    method: String,
    headers: &[(String, String)],
    body: Option<Vec<u8>>,
    body_stream: Option<u32>,
    timeout_ms: Option<u64>,
) -> FetchRequest {
    let mut out = rt_net::Headers::new();
    for (name, value) in headers {
        out.append(name.clone(), value.clone());
    }
    // `Method<'static>` borrows its spelling; leak the (rare, per-request) token.
    let method_token: &'static str = Box::leak(method.into_boxed_str());
    FetchRequest {
        method: rt_net::Method::from_bytes(method_token.as_bytes()),
        url,
        headers: out,
        body: body.unwrap_or_default(),
        body_stream,
        timeout: timeout_ms
            .filter(|ms| *ms > 0)
            .map(|ms| Duration::from_millis(ms.min(3_600_000)))
            .unwrap_or(Duration::from_secs(30)),
    }
}

pub(crate) fn header_pairs(headers: &rt_net::Headers) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            (
                name.to_string(),
                String::from_utf8_lossy(value).into_owned(),
            )
        })
        .collect()
}
