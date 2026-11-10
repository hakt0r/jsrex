//! The stored h3 tasks: one per connection, polled once per tick ([`crate::drive`]).
//!
//! `h3`'s connection API is async; here each connection is a self-contained
//! future that *owns* its `h3::Connection` (so there is no self-reference) and
//! talks to the tick loop over shared queues. Requests are staged for JS, and the
//! JS handler's response arrives on a `tokio::sync` channel (sync-only, no I/O
//! backend) that wakes the tick waker.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use bytes::{Buf, Bytes};
use http::{HeaderMap, Request, Response};

use crate::h3_adapter::{BidiStreamHandle, QuicConn};
use crate::shutdown::Shutdown;
use crate::types::{FetchRequest, FetchResponse, ResponseDescriptor, StagedRequest};
use crate::waker::TickWaker;

/// One in-flight request's answer slot. `respond` fills `desc` and wakes the
/// connection's tick waker; the waiting h3 task picks it up on the next poll.
struct PendingResponse {
    desc: Option<ResponseDescriptor>,
    waker: TickWaker,
}

/// Server-side handoff: staged requests and their response slots, keyed by id.
pub(crate) struct ServerSide {
    requests: RefCell<VecDeque<StagedRequest>>,
    pending: RefCell<HashMap<u64, PendingResponse>>,
    next_id: Cell<u64>,
    waker: TickWaker,
}

impl ServerSide {
    pub(crate) fn new(waker: TickWaker) -> Self {
        Self {
            requests: RefCell::new(VecDeque::new()),
            pending: RefCell::new(HashMap::new()),
            next_id: Cell::new(0),
            waker,
        }
    }

    pub(crate) fn take_requests(&self) -> Vec<StagedRequest> {
        self.requests.borrow_mut().drain(..).collect()
    }

    /// Route a response to its waiting h3 task by waking that connection.
    pub(crate) fn respond(&self, desc: ResponseDescriptor) {
        let waker = {
            let mut pending = self.pending.borrow_mut();
            match pending.get_mut(&desc.id) {
                Some(slot) => {
                    slot.desc = Some(desc);
                    slot.waker.clone()
                }
                None => return,
            }
        };
        waker.mark();
    }

    fn finish(&self, id: u64) {
        self.pending.borrow_mut().remove(&id);
    }

    fn take_desc(&self, id: u64) -> Option<ResponseDescriptor> {
        self.pending.borrow_mut().get_mut(&id)?.desc.take()
    }

    fn stage(
        &self,
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        waker: &TickWaker,
    ) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.pending.borrow_mut().insert(
            id,
            PendingResponse {
                desc: None,
                waker: waker.clone(),
            },
        );
        self.requests.borrow_mut().push_back(StagedRequest {
            id,
            method,
            target,
            headers,
            body,
        });
        self.waker.mark();
        id
    }
}

/// Removes a request's slot however its h3 task ends (answer sent, or the
/// connection died mid-flight).
struct RequestSlot {
    side: Rc<ServerSide>,
    id: u64,
}

impl Drop for RequestSlot {
    fn drop(&mut self) {
        self.side.finish(self.id);
    }
}

/// Wait for the JS handler's answer. `Pending` registers no waker: `respond`
/// marks the connection's own tick waker, which is what schedules this task.
struct WaitResponse<'a> {
    side: &'a ServerSide,
    id: u64,
}

impl Future for WaitResponse<'_> {
    type Output = Option<ResponseDescriptor>;

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.side.take_desc(self.id) {
            Some(desc) => Poll::Ready(Some(desc)),
            None => Poll::Pending,
        }
    }
}

/// Client-side handoff: the one request to send and the one response it produced.
pub(crate) struct ClientSide {
    request: RefCell<Option<FetchRequest>>,
    result: RefCell<Option<Result<FetchResponse, String>>>,
    dynamic_blocks: Cell<u64>,
    zero_rtt: Cell<(bool, bool)>,
}

impl ClientSide {
    pub(crate) fn new(request: FetchRequest) -> Self {
        Self {
            request: RefCell::new(Some(request)),
            result: RefCell::new(None),
            dynamic_blocks: Cell::new(0),
            zero_rtt: Cell::new((false, false)),
        }
    }

    pub(crate) fn set_zero_rtt(&self, attempted: bool, accepted: bool) {
        self.zero_rtt.set((attempted, accepted));
    }

    pub(crate) fn zero_rtt_attempted(&self) -> bool {
        self.zero_rtt.get().0
    }

    pub(crate) fn zero_rtt_accepted(&self) -> bool {
        self.zero_rtt.get().1
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(self.result.borrow().as_ref(), Some(Err(_)))
    }

    pub(crate) fn take_result(&self) -> Option<Result<FetchResponse, String>> {
        self.result.borrow_mut().take()
    }

    pub(crate) fn dynamic_blocks(&self) -> u64 {
        self.dynamic_blocks.get()
    }

    /// Record a terminal failure if the request has not already resolved (the
    /// connection died before an h3 response was read).
    pub(crate) fn fail(&self, message: &str) {
        let mut result = self.result.borrow_mut();
        if result.is_none() {
            *result = Some(Err(message.to_string()));
        }
    }

    fn take_request(&self) -> Result<FetchRequest, String> {
        self.request
            .borrow_mut()
            .take()
            .ok_or_else(|| "rt-quic: no request staged".to_string())
    }
}

enum Next {
    Shutdown,
    Done,
    Request(Option<h3::server::RequestResolver<QuicConn, Bytes>>),
}

/// Serve one QUIC connection: accept requests concurrently, stage them for JS,
/// send responses. A slow (possibly awaited) handler never blocks the next
/// request on the same connection.
pub(crate) async fn run_server(
    adapter: QuicConn,
    side: Rc<ServerSide>,
    shutdown: Shutdown,
    max_concurrent: usize,
) {
    let tick = adapter.waker().clone();
    let mut conn = match h3::server::Connection::new(adapter).await {
        Ok(conn) => conn,
        Err(_) => return,
    };
    let mut inflight: Vec<Pin<Box<dyn Future<Output = ()>>>> = Vec::new();
    let mut closing = false;
    loop {
        match next_event(&mut conn, &mut inflight, &shutdown, closing).await {
            Next::Shutdown => {
                closing = true;
                let _ = conn.shutdown(0).await;
                yield_tick().await;
            }
            Next::Done | Next::Request(None) => return,
            Next::Request(Some(resolver)) if closing || inflight.len() >= max_concurrent => {
                inflight.push(Box::pin(reject_request(resolver, tick.clone())));
            }
            Next::Request(Some(resolver)) => {
                inflight.push(Box::pin(handle_request(
                    resolver,
                    Rc::clone(&side),
                    tick.clone(),
                )));
            }
        }
    }
}

/// Poll the in-flight request futures and the next `accept` together. Shutdown is
/// only reported once; afterwards `accept` drives the graceful close and wakes
/// when every request has completed.
async fn next_event(
    conn: &mut h3::server::Connection<QuicConn, Bytes>,
    inflight: &mut Vec<Pin<Box<dyn Future<Output = ()>>>>,
    shutdown: &Shutdown,
    closing: bool,
) -> Next {
    let mut accept = Box::pin(conn.accept());
    poll_fn(|cx| {
        poll_inflight(inflight, cx);
        if !closing {
            shutdown.register(cx.waker());
            if shutdown.triggered() {
                return Poll::Ready(Next::Shutdown);
            }
        } else if inflight.is_empty() {
            return Poll::Ready(Next::Done);
        }
        match accept.as_mut().poll(cx) {
            Poll::Ready(Ok(Some(resolver))) => Poll::Ready(Next::Request(Some(resolver))),
            Poll::Ready(_) => Poll::Ready(Next::Request(None)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

/// Return `Pending` exactly once, waking for the next tick. This lets the GOAWAY
/// queued by `shutdown` reach `poll_transmit` before the h3 connection is dropped
/// (and its close code queued) on the following tick.
async fn yield_tick() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

fn poll_inflight(inflight: &mut Vec<Pin<Box<dyn Future<Output = ()>>>>, cx: &mut Context<'_>) {
    let mut index = 0;
    while index < inflight.len() {
        if inflight[index].as_mut().poll(cx).is_ready() {
            drop(inflight.swap_remove(index));
        } else {
            index += 1;
        }
    }
}

async fn handle_request(
    resolver: h3::server::RequestResolver<QuicConn, Bytes>,
    side: Rc<ServerSide>,
    tick: TickWaker,
) {
    let (request, mut stream) = match resolver.resolve_request().await {
        Ok(pair) => pair,
        Err(_) => return,
    };
    let body = read_body(&mut stream).await;
    let (method, target, headers) = request_parts(&request);
    let id = side.stage(method, target, headers, body, &tick);
    let slot = RequestSlot {
        side: Rc::clone(&side),
        id,
    };
    let Some(desc) = (WaitResponse { side: &side, id }).await else {
        return;
    };
    send_response(&mut stream, desc).await;
    drop(slot);
    tick.mark();
}

/// Answer a request the server refuses (over its concurrent-stream budget).
async fn reject_request(resolver: h3::server::RequestResolver<QuicConn, Bytes>, tick: TickWaker) {
    let Ok((_request, mut stream)) = resolver.resolve_request().await else {
        return;
    };
    let Ok(response) = Response::builder().status(503).body(()) else {
        return;
    };
    if stream.send_response(response).await.is_err() {
        return;
    }
    let _ = stream.finish().await;
    tick.mark();
}

async fn read_body(stream: &mut h3::server::RequestStream<BidiStreamHandle, Bytes>) -> Vec<u8> {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = stream.recv_data().await {
        body.extend_from_slice(chunk.chunk());
    }
    body
}

async fn send_response(
    stream: &mut h3::server::RequestStream<BidiStreamHandle, Bytes>,
    desc: ResponseDescriptor,
) {
    let response = match build_response(&desc) {
        Ok(response) => response,
        Err(_) => return,
    };
    if stream.send_response(response).await.is_err() {
        return;
    }
    if !desc.body.is_empty() && stream.send_data(desc.body).await.is_err() {
        return;
    }
    let _ = stream.finish().await;
}

fn build_response(desc: &ResponseDescriptor) -> Result<Response<()>, http::Error> {
    let mut builder = Response::builder().status(desc.status);
    for (name, value) in &desc.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder.body(())
}

fn request_parts(request: &Request<()>) -> (String, String, Vec<(String, String)>) {
    let method = request.method().as_str().to_string();
    let target = request
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let mut headers = headers_of(request.headers());
    // HTTP/3 carries the target authority as `:authority`, never as a header, so
    // any host-routing consumer would see no host at all. Expose it as `host`,
    // which is what the `Request` surface (and every router) reads.
    let named = request.uri().authority().map(|a| a.as_str()).or_else(|| {
        headers
            .iter()
            .find(|(name, _)| name == "host")
            .map(|(_, value)| value.as_str())
    });
    if let Some(authority) = named {
        if !headers.iter().any(|(name, _)| name == "host") {
            headers.push(("host".to_string(), authority.to_string()));
        }
    }
    (method, target, headers)
}

fn headers_of(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect()
}

/// Perform one HTTP/3 request on a fresh QUIC connection.
pub(crate) async fn run_client(adapter: QuicConn, side: Rc<ClientSide>) {
    let result = client_roundtrip(adapter, &side).await;
    *side.result.borrow_mut() = Some(result);
}

async fn client_roundtrip(
    adapter: QuicConn,
    side: &Rc<ClientSide>,
) -> Result<FetchResponse, String> {
    let tick = adapter.waker().clone();
    let (mut conn, sender) = h3::client::new(adapter).await.map_err(err_string)?;
    let request = side.take_request()?;
    let mut exchange = Box::pin(client_exchange(sender, request, tick));
    let result = std::future::poll_fn(|cx| {
        if let Poll::Ready(result) = exchange.as_mut().poll(cx) {
            return Poll::Ready(result);
        }
        match conn.poll_close(cx) {
            Poll::Ready(_) => Poll::Ready(Err(
                "rt-quic: connection closed before a response".to_string()
            )),
            Poll::Pending => Poll::Pending,
        }
    })
    .await;
    side.dynamic_blocks.set(conn.qpack_dynamic_blocks());
    result
}

async fn client_exchange(
    mut sender: h3::client::SendRequest<QuicConn, Bytes>,
    request: FetchRequest,
    tick: TickWaker,
) -> Result<FetchResponse, String> {
    let head = build_request(&request)?;
    let mut stream = sender.send_request(head).await.map_err(err_string)?;
    tick.mark();
    if !request.body.is_empty() {
        stream
            .send_data(Bytes::from(request.body))
            .await
            .map_err(err_string)?;
    }
    stream.finish().await.map_err(err_string)?;
    let response = stream.recv_response().await.map_err(err_string)?;
    let status = response.status().as_u16();
    let headers = headers_of(response.headers());
    let mut body = Vec::new();
    while let Some(chunk) = stream.recv_data().await.map_err(err_string)? {
        body.extend_from_slice(chunk.chunk());
    }
    Ok(FetchResponse {
        status,
        headers,
        body,
    })
}

fn build_request(request: &FetchRequest) -> Result<Request<()>, String> {
    let mut builder = Request::builder()
        .method(request.method.as_str())
        .uri(request.target.as_str());
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder.body(()).map_err(err_string)
}

fn err_string(e: impl std::fmt::Display) -> String {
    e.to_string()
}
