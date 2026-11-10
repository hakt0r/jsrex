use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::{
    register_stream, BodyDecoder, BodyKind, BodyStream, Chunk, FetchRequest, FetchStarted, Pulled,
    Url,
};
use rt_ring::{FdRef, Op, Reactor};

use rt_http_common::arena::{self, SlotArena};
use rt_http_common::http2::ALPN_H2;
use rt_http_common::sys;
use rt_http_common::tls::{ClientConfig, TlsConn};

use super::session::{self, SessionKey};
use super::tls_client::TlsClient;
use super::wire::{await_op, set_nodelay};
use super::{http1_config, needs_h1, CLIENT_TX_COUNT};

/// Plaintext read size per pull; a TLS record is at most 16 KiB plus slack.
const READ_CHUNK: usize = 32 * 1024;

/// Open an `https` request, read the response head, and register its body as a
/// pullable stream. TLS h1 streams the decrypted body incrementally; an
/// ALPN-negotiated h2 connection streams its DATA frames (see `h2`).
pub async fn start_fetch_stream(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
    config: ClientConfig,
    connect_addr: Option<SocketAddr>,
    server_name: Option<&str>,
) -> io::Result<FetchStarted> {
    let (url, addr, name, key_name) = resolve_target(request, connect_addr, server_name).await?;
    let deadline = Instant::now() + request.timeout;
    let h1 = needs_h1(request);
    let config = if h1 { http1_config(&config) } else { config };

    let key = SessionKey::new("https", &key_name, url.port, "h2");
    if !h1 {
        if let Some(reused) = session::take(reactor, &key) {
            match session::start_stream(reused, request, &url, deadline).await {
                Ok(started) => return Ok(started),
                Err(e) if session::retryable(&e) => {}
                Err(e) => return Err(e),
            }
        }
    }

    arena::ensure_recv_arena(reactor)?;
    let tx = SlotArena::new(Arc::clone(reactor), arena::TX_SLOT, CLIENT_TX_COUNT)?;
    let fd = sys::tcp_socket(addr)?;
    set_nodelay(fd);
    let connect_op = reactor.submit(Op::Connect {
        fd: FdRef::raw(fd),
        addr: sys::tcp_sockaddr(addr),
    })?;
    match await_op(reactor, connect_op, deadline).await {
        Ok(c) if c.result == 0 => {}
        Ok(c) => {
            sys::close(fd);
            return Err(io::Error::from_raw_os_error(-c.result));
        }
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    }

    let tls = TlsConn::client(config, name)?;
    let recv_op = match reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    };
    let mut client = TlsClient::new(Arc::clone(reactor), fd, recv_op, tls, tx);
    if let Err(e) = client.handshake(deadline).await {
        client.close();
        return Err(e);
    }
    if client.tls.alpn_protocol().as_deref() == Some(ALPN_H2) {
        let h2 = session::tls_session(reactor, &url, &key_name, client);
        return session::start_stream(h2, request, &url, deadline).await;
    }
    if let Err(e) = client.send_h1(request, &url, deadline).await {
        client.close();
        return Err(e);
    }
    start_h1(client, request.timeout, deadline).await
}

/// Read the h1 response head over TLS, then register the body stream.
async fn start_h1(
    mut client: TlsClient,
    timeout: Duration,
    deadline: Instant,
) -> io::Result<FetchStarted> {
    let mut scratch = vec![0u8; READ_CHUNK];
    let mut staged = Vec::new();
    let head = loop {
        let n = match client.read_some(&mut scratch, deadline).await {
            Ok(n) => n,
            Err(e) => {
                client.close();
                return Err(e);
            }
        };
        if n == 0 {
            client.close();
            return Err(unexpected_eof());
        }
        staged.extend_from_slice(&scratch[..n]);
        match rt_net::parse_head(&staged).map_err(parse_error)? {
            Some(head) => break head,
            None => {}
        }
    };

    let framing = match head.kind {
        BodyKind::Length(n) => Framing::Len(n),
        BodyKind::Eof => Framing::Eof,
        BodyKind::Chunked => Framing::Chunked(BodyDecoder::new(BodyKind::Chunked)),
    };
    let pre = if staged.len() > head.head_len {
        staged.split_off(head.head_len)
    } else {
        Vec::new()
    };
    let body = TlsBody {
        client,
        framing,
        pre,
        pending: VecDeque::new(),
        done: false,
        timeout,
        deadline: Instant::now() + timeout,
        scratch,
    };
    Ok(FetchStarted {
        id: register_stream(Box::new(body)),
        status: head.status,
        reason: head.reason,
        headers: head.headers,
    })
}

/// How a decrypted response body is framed. `Len`/`Eof` bodies are delivered as
/// the very buffer rustls decrypts into (no intermediate decode copy); `Chunked`
/// must de-chunk, so its output is a decoded copy.
enum Framing {
    Len(usize),
    Eof,
    Chunked(BodyDecoder),
}

/// A decrypted TLS/1.1 response body, delivered incrementally as owned chunks.
struct TlsBody {
    client: TlsClient,
    framing: Framing,
    /// Leftover body bytes already read alongside the head.
    pre: Vec<u8>,
    /// Decoded chunked output not yet handed to the caller.
    pending: VecDeque<Vec<u8>>,
    done: bool,
    timeout: Duration,
    deadline: Instant,
    scratch: Vec<u8>,
}

impl BodyStream for TlsBody {
    fn pull<'a>(&'a mut self) -> Pin<Box<dyn Future<Output = io::Result<Pulled>> + 'a>> {
        Box::pin(self.next())
    }

    fn cancel(&mut self) {
        self.close();
    }
}

impl Drop for TlsBody {
    fn drop(&mut self) {
        self.close();
    }
}

impl TlsBody {
    async fn next(&mut self) -> io::Result<Pulled> {
        let mut chunks = Vec::new();
        loop {
            self.fill(&mut chunks).await?;
            if !chunks.is_empty() || self.done {
                return Ok(Pulled {
                    chunks,
                    done: self.done,
                });
            }
        }
    }

    /// Produce at most one drain's worth of chunks for the current framing.
    async fn fill(&mut self, chunks: &mut Vec<Chunk>) -> io::Result<()> {
        let Self {
            client,
            framing,
            pre,
            pending,
            done,
            timeout,
            deadline,
            scratch,
        } = self;
        match framing {
            Framing::Len(remaining) => {
                if *remaining == 0 {
                    *done = true;
                    return Ok(());
                }
                if !pre.is_empty() {
                    let mut buf = std::mem::take(pre);
                    let take = (*remaining).min(buf.len());
                    buf.truncate(take);
                    *remaining -= take;
                    *done = *remaining == 0;
                    chunks.push(Chunk::Owned(buf));
                    return Ok(());
                }
                let mut buf = vec![0u8; (*remaining).min(READ_CHUNK)];
                let n = client.read_some(&mut buf, *deadline).await?;
                if n == 0 {
                    return Err(unexpected_eof());
                }
                *deadline = Instant::now() + *timeout;
                buf.truncate(n);
                *remaining -= n;
                *done = *remaining == 0;
                chunks.push(Chunk::Owned(buf));
            }
            Framing::Eof => {
                if !pre.is_empty() {
                    chunks.push(Chunk::Owned(std::mem::take(pre)));
                    return Ok(());
                }
                let mut buf = vec![0u8; READ_CHUNK];
                let n = client.read_some(&mut buf, *deadline).await?;
                if n == 0 {
                    *done = true;
                    return Ok(());
                }
                *deadline = Instant::now() + *timeout;
                buf.truncate(n);
                chunks.push(Chunk::Owned(buf));
            }
            Framing::Chunked(decoder) => {
                while let Some(data) = pending.pop_front() {
                    chunks.push(Chunk::Owned(data));
                }
                if !chunks.is_empty() || *done {
                    return Ok(());
                }
                let bytes = if !pre.is_empty() {
                    std::mem::take(pre)
                } else {
                    scratch.resize(READ_CHUNK, 0);
                    let n = client.read_some(scratch, *deadline).await?;
                    if n == 0 {
                        if decoder.ended_at_eof() {
                            *done = true;
                            return Ok(());
                        }
                        return Err(unexpected_eof());
                    }
                    *deadline = Instant::now() + *timeout;
                    std::mem::take(scratch)
                };
                let (data, ended) = decoder.push(&bytes)?;
                if !data.is_empty() {
                    pending.push_back(data);
                }
                *done = ended;
            }
        }
        Ok(())
    }

    fn close(&mut self) {
        self.client.close();
    }
}

async fn resolve_target(
    request: &FetchRequest,
    connect_addr: Option<SocketAddr>,
    server_name: Option<&str>,
) -> io::Result<(
    Url,
    SocketAddr,
    rustls::pki_types::ServerName<'static>,
    String,
)> {
    let url = Url::parse(&request.url)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    if url.scheme != "https" {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("rt-http fetch: scheme {:?} is not https", url.scheme),
        ));
    }
    let addr = match connect_addr {
        Some(addr) => addr,
        None => resolve_addr(&url).await?,
    };
    let host = server_name.unwrap_or(&url.host).to_string();
    let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-http: invalid TLS server name",
        )
    })?;
    Ok((url, addr, name, host))
}

async fn resolve_addr(url: &Url) -> io::Result<SocketAddr> {
    if let Ok(addr) = url.socket_addr() {
        return Ok(addr);
    }
    rt_net::resolve_host(&url.host, url.port)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "rt-http fetch: host resolved to no addresses",
            )
        })
}

fn parse_error(e: rt_net::ParseError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

fn unexpected_eof() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "rt-http fetch: connection closed before a complete response",
    )
}
