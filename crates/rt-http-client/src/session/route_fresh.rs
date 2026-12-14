use super::*;

/// Reap fresh completions, route watched ones into the retained set, and hand
/// everything else back to the next engine tick.
pub(crate) fn route_fresh(reactor: &Reactor) {
    let mut scratch = Vec::new();
    reactor.drain_fresh(&mut scratch);
    reactor.defer(scratch);
    retire::progress(reactor);
}


/// Whether a failure on a reused connection is worth one fresh retry.
pub(crate) fn retryable(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::NotConnected
            | io::ErrorKind::WriteZero
    )
}


/// Build the client request field block: pseudo-headers derived from `url`, plus
/// the caller's headers with the connection-specific ones stripped (HTTP/2
/// forbids them). Names are lowercased as HPACK requires.
pub(crate) fn build_request(request: &FetchRequest, url: &Url) -> io::Result<H2Request> {
    let mut fields = Vec::with_capacity(request.headers.len() + 4);
    fields.push((
        b":method".to_vec(),
        request.method.as_str().as_bytes().to_vec(),
    ));
    fields.push((b":scheme".to_vec(), url.scheme.as_bytes().to_vec()));
    fields.push((b":authority".to_vec(), url.host_header().into_bytes()));
    fields.push((b":path".to_vec(), url.request_target().into_bytes()));
    for (name, value) in request.headers.iter() {
        if is_connection_header(name) {
            continue;
        }
        fields.push((name.to_ascii_lowercase().into_bytes(), value.to_vec()));
    }
    Ok(H2Request {
        fields,
        body: request.body.clone(),
    })
}


pub(crate) fn is_connection_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host" | "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade"
    )
}


pub(crate) fn into_headers(pairs: Vec<(String, String)>) -> Headers {
    let mut headers = Headers::with_capacity(pairs.len());
    for (name, value) in pairs {
        headers.append(name, value.into_bytes());
    }
    headers
}


pub(crate) fn into_response(response: H2Response) -> FetchedResponse {
    let mut headers = Headers::with_capacity(response.headers.len());
    for (name, value) in response.headers {
        headers.append(name, value.into_bytes());
    }
    FetchedResponse {
        status: response.status,
        reason: response.reason,
        // `rt_net::Version` has no HTTP/2 variant, and `fetch` callers never
        // observe this field (the engine's reply drops it).
        version: Version::Http11,
        headers,
        body: rt_net::FetchedBody::Owned(response.body),
    }
}


pub(crate) fn eof() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "rt-http fetch: connection closed before the response completed",
    )
}


pub(crate) fn timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "rt-http fetch: HTTP/2 response timed out",
    )
}
