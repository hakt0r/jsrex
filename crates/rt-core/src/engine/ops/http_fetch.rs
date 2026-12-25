use std::cell::RefCell;
use std::io;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;

use deno_core::op2;
use deno_core::OpState;

use super::super::arena::register_stream_chunk;
use super::super::wire::BodyBytes;
use super::super::{BufRefArg, RuntimeState};
use super::fetch::{header_pairs, pull_stream, request_from_parts, FetchReply};

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpFetchArgs {
    #[serde(default)]
    url: String,
    #[serde(default)]
    method: String,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body: Option<BodyBytes>,
    #[serde(rename = "caCert", default)]
    ca_cert: Option<String>,
    #[serde(default)]
    address: Option<String>,
    #[serde(rename = "serverName", default)]
    server_name: Option<String>,
    #[serde(default)]
    h2c: bool,
    /// Stream the body from this upload queue instead of `body`.
    #[serde(rename = "uploadId", default)]
    upload_id: Option<u32>,
    #[serde(rename = "streamId", default)]
    stream_id: Option<u64>,
    /// Override the per-request budget (default 30 s) for large uploads.
    #[serde(rename = "timeoutMs", default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    cancel: bool,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpUploadArgs {
    id: u32,
    #[serde(default)]
    chunk: Option<BodyBytes>,
    #[serde(default)]
    end: bool,
}

/// `op_http_fetch` — the native `https` (and h2c) fetch behind `rt:http`. Opens
/// the request and returns the head plus a stream id; later calls pull body
/// chunks for that id.
#[op2]
#[serde]
pub(crate) async fn op_http_fetch(
    state: Rc<RefCell<OpState>>,
    #[serde] args: HttpFetchArgs,
) -> Result<FetchReply, io::Error> {
    if let Some(id) = args.stream_id {
        let mut reply = pull_stream(id, args.cancel).await?;
        chunk_views(&mut reply);
        return Ok(reply);
    }
    let reactor = {
        let state = state.borrow();
        Arc::clone(&state.borrow::<RuntimeState>().reactor)
    };
    let upload = args.upload_id;
    if args.h2c && upload.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "rt:http fetch: streamed request bodies need TLS, not h2c",
        ));
    }
    if let Some(id) = upload {
        rt_http::register_upload(id);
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
    let connect_addr = parse_address(args.address.as_deref())?;

    let started = if args.h2c {
        rt_http::start_h2c_stream(&reactor, &request, connect_addr).await
    } else {
        let config = match args.ca_cert {
            Some(pem) => rt_http::client_config_with_ca_pem(pem.as_bytes())?,
            None => rt_http::client_config(),
        };
        rt_http::start_fetch_stream(
            &reactor,
            &request,
            config,
            connect_addr,
            args.server_name.as_deref(),
        )
        .await
    };
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            if let Some(id) = upload {
                rt_http::cancel_upload(id);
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

/// `op_http_fetch_upload_register` — create a streamed HTTPS request body queue
/// synchronously so the first chunk cannot race the async start op.
#[op2(fast)]
pub(crate) fn op_http_fetch_upload_register(id: u32) {
    rt_http::register_upload(id);
}

/// `op_http_fetch_upload` — queue a chunk of a streamed HTTPS request body. The
/// op resolves once the transport has room, so a producer cannot outrun a slow
/// uplink.
#[op2]
pub(crate) async fn op_http_fetch_upload(#[serde] args: HttpUploadArgs) -> Result<(), io::Error> {
    let chunk = args.chunk.map(|body| body.0).unwrap_or_default();
    rt_http::push_upload(args.id, chunk, args.end).await
}

/// `op_http_fetch_upload_cancel` — abort a streamed HTTPS request body.
#[op2(fast)]
pub(crate) fn op_http_fetch_upload_cancel(id: u32) {
    rt_http::cancel_upload(id);
}

/// Hand each owned TLS/h2 chunk to JS as a **view over the buffer it already
/// occupies** instead of serializing a fresh `Uint8Array` copy (CONTRACTS §7).
/// The native bytes move into the stream-view registry; `core.view` aliases them
/// and `core.release` drops them.
fn chunk_views(reply: &mut FetchReply) {
    for chunk in &mut reply.chunks {
        let Some(body) = chunk.body.take() else {
            continue;
        };
        if body.0.is_empty() {
            continue;
        }
        let len = body.0.len() as u32;
        let arena = register_stream_chunk(body.0);
        chunk.body_ref = Some(BufRefArg {
            arena,
            offset: 0,
            len,
        });
    }
}

fn parse_address(address: Option<&str>) -> io::Result<Option<SocketAddr>> {
    match address {
        None => Ok(None),
        Some(addr) => addr.parse::<SocketAddr>().map(Some).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt:http fetch: bad address {addr:?}"),
            )
        }),
    }
}
