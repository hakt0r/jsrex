//! Cleartext HTTP/2 (h2c) with connection reuse.
//!
//! The first request dials the target and establishes a prior-knowledge h2c
//! session; later requests for the same `(scheme, host, port, alpn)` borrow that
//! session from the pool. A server that closed an idle connection costs exactly
//! one retry on a fresh connection.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use rt_net::{FetchRequest, FetchStarted, FetchedResponse, Url};
use rt_ring::Reactor;

use super::session::{self, H2Session, SessionKey};

/// Perform an `http` request with **prior-knowledge h2c**: speak HTTP/2 over a
/// cleartext socket, with no `Upgrade` negotiation. The server must already know
/// HTTP/2 is coming (it detects the connection preface).
pub async fn fetch_h2c(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
    connect_addr: Option<SocketAddr>,
) -> io::Result<FetchedResponse> {
    let (url, addr, deadline) = target(request, connect_addr)?;
    let key = SessionKey::new("http", &url.host, url.port, "h2");
    let mut retried = false;
    loop {
        let (session, reused) = acquire(reactor, &url, addr, deadline, &key).await?;
        match session::roundtrip(session, request, &url, deadline).await {
            Ok(response) => return Ok(response),
            Err(e) if reused && !retried && session::retryable(&e) => retried = true,
            Err(e) => return Err(e),
        }
    }
}

/// Prior-knowledge h2c as a pullable body stream: DATA frames reach JS as they
/// arrive, exactly like the TLS h2 path.
pub async fn start_h2c_stream(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
    connect_addr: Option<SocketAddr>,
) -> io::Result<FetchStarted> {
    let (url, addr, deadline) = target(request, connect_addr)?;
    let key = SessionKey::new("http", &url.host, url.port, "h2");
    let mut retried = false;
    loop {
        let (session, reused) = acquire(reactor, &url, addr, deadline, &key).await?;
        match session::start_stream(session, request, &url, deadline).await {
            Ok(started) => return Ok(started),
            Err(e) if reused && !retried && session::retryable(&e) => retried = true,
            Err(e) => return Err(e),
        }
    }
}

async fn acquire(
    reactor: &Arc<Reactor>,
    url: &Url,
    addr: SocketAddr,
    deadline: Instant,
    key: &SessionKey,
) -> io::Result<(H2Session, bool)> {
    match session::take(reactor, key) {
        Some(session) => Ok((session, true)),
        None => Ok((
            session::connect_clear(reactor, url, addr, deadline).await?,
            false,
        )),
    }
}

fn target(
    request: &FetchRequest,
    connect_addr: Option<SocketAddr>,
) -> io::Result<(Url, SocketAddr, Instant)> {
    let url = Url::parse(&request.url)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    if url.scheme != "http" {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("rt-http h2c fetch: scheme {:?} is not http", url.scheme),
        ));
    }
    let addr = match connect_addr {
        Some(addr) => addr,
        None => url.socket_addr()?,
    };
    Ok((url, addr, Instant::now() + request.timeout))
}
