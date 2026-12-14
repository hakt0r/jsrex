use super::*;

pub(crate) fn request_parts(request: &Request<()>) -> (String, String, Vec<(String, String)>) {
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


pub(crate) fn headers_of(headers: &HeaderMap) -> Vec<(String, String)> {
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


pub(crate) async fn client_roundtrip(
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


pub(crate) async fn client_exchange(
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


pub(crate) fn build_request(request: &FetchRequest) -> Result<Request<()>, String> {
    let mut builder = Request::builder()
        .method(request.method.as_str())
        .uri(request.target.as_str());
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder.body(()).map_err(err_string)
}


pub(crate) fn err_string(e: impl std::fmt::Display) -> String {
    e.to_string()
}
