use std::future::Future;
use std::io;
use std::time::Duration;

use tokio::net::TcpStream;

use super::frame::{self, Frame, Kind};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerError {
    pub code: u16,
    pub message: String,
}

impl PeerError {
    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref::<Self>()
    }
}

impl std::fmt::Display for PeerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "peer error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for PeerError {}

pub async fn status(peer: &str, token: Option<&str>) -> io::Result<frame::Status> {
    let reply = request(peer, token, Kind::StatusReq, &[]).await?;
    match reply.kind {
        Kind::StatusRep => frame::Status::decode(&reply.payload),
        Kind::Error => Err(peer_error(&reply.payload)),
        other => Err(unexpected(other)),
    }
}

pub async fn zone(peer: &str, token: Option<&str>) -> io::Result<frame::Zone> {
    let reply = request(peer, token, Kind::ZoneReq, &[]).await?;
    match reply.kind {
        Kind::ZoneRep => frame::Zone::decode(&reply.payload),
        Kind::Error => Err(peer_error(&reply.payload)),
        other => Err(unexpected(other)),
    }
}

pub async fn export(peer: &str, token: Option<&str>, from: u64) -> io::Result<frame::Export> {
    let payload = frame::export_req(from);
    let reply = request(peer, token, Kind::ExportReq, &payload).await?;
    match reply.kind {
        Kind::ExportRep => frame::Export::decode(&reply.payload),
        Kind::Error => Err(peer_error(&reply.payload)),
        other => Err(unexpected(other)),
    }
}

pub async fn send(
    peer: &str,
    token: Option<&str>,
    kind: Kind,
    payload: &[u8],
) -> io::Result<frame::Ack> {
    let reply = request(peer, token, kind, payload).await?;
    match reply.kind {
        Kind::Ack => frame::Ack::decode(&reply.payload),
        Kind::Error => Err(peer_error(&reply.payload)),
        other => Err(unexpected(other)),
    }
}

pub async fn publish(
    peer: &str,
    token: Option<&str>,
    if_seq: u64,
    owner: &str,
    data: &str,
) -> io::Result<frame::Ack> {
    let payload = frame::publish_payload(if_seq, owner, data)?;
    send(peer, token, Kind::Publish, &payload).await
}

async fn request(peer: &str, token: Option<&str>, kind: Kind, payload: &[u8]) -> io::Result<Frame> {
    let (host, port) = endpoint(peer)?;
    let mut stream = connect(&host, port).await?;
    let hello = token.unwrap_or_default().as_bytes();
    timed(IO_TIMEOUT, frame::write_frame(&mut stream, Kind::Hello, hello)).await?;
    timed(IO_TIMEOUT, frame::write_frame(&mut stream, kind, payload)).await?;
    timed(IO_TIMEOUT, frame::read_frame(&mut stream)).await
}

pub fn endpoint(peer: &str) -> io::Result<(String, u16)> {
    let peer = peer.strip_prefix("http://").unwrap_or(peer);
    let peer = peer.strip_suffix('/').unwrap_or(peer);
    if peer.is_empty()
        || peer.contains('/')
        || peer
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(invalid("peer must be host:port"));
    }
    if let Some(rest) = peer.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(|| invalid("bad IPv6 peer"))?;
        let port = tail.strip_prefix(':').ok_or_else(|| invalid("peer needs a port"))?;
        return Ok((host.to_string(), parse_port(port)?));
    }
    let (host, port) = peer
        .rsplit_once(':')
        .ok_or_else(|| invalid("peer needs a port"))?;
    if host.is_empty() {
        return Err(invalid("peer needs a host"));
    }
    Ok((host.to_string(), parse_port(port)?))
}

fn parse_port(text: &str) -> io::Result<u16> {
    text.parse().map_err(|_| invalid("invalid peer port"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

async fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let connect = TcpStream::connect((host, port));
    timed(CONNECT_TIMEOUT, connect).await
}

async fn timed<T>(
    timeout: Duration,
    future: impl Future<Output = io::Result<T>>,
) -> io::Result<T> {
    tokio::time::timeout(timeout, future)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "peer i/o timeout"))?
}

fn peer_error(payload: &[u8]) -> io::Error {
    let (code, message) = frame::decode_error(payload);
    io::Error::new(io::ErrorKind::InvalidData, PeerError { code, message })
}

fn unexpected(kind: Kind) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("unexpected reply {kind:?}"),
    )
}
