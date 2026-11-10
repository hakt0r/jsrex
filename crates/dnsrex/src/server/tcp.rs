use std::io;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::Shared;

const IDLE: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 65_535;

pub fn bind(addr: SocketAddr) -> io::Result<std::net::TcpListener> {
    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    if addr.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    socket.set_reuse_address(true)?;
    socket.bind(&addr.into())?;
    socket.listen(1024)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

pub async fn serve(listeners: Vec<std::net::TcpListener>, shared: Arc<Shared>) -> io::Result<()> {
    let permits = Arc::new(tokio::sync::Semaphore::new(1024));
    let mut accepting = tokio::task::JoinSet::new();
    for listener in listeners {
        let listener = TcpListener::from_std(listener)?;
        accepting.spawn(accept_loop(listener, Arc::clone(&shared), Arc::clone(&permits)));
    }
    while let Some(joined) = accepting.join_next().await {
        match joined {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(error),
            Err(error) => return Err(io::Error::new(io::ErrorKind::Other, error.to_string())),
        }
    }
    Ok(())
}

async fn accept_loop(
    listener: TcpListener,
    shared: Arc<Shared>,
    permits: Arc<tokio::sync::Semaphore>,
) -> io::Result<()> {
    loop {
        if shared.stopped() {
            return Ok(());
        }
        match tokio::time::timeout(Duration::from_secs(1), listener.accept()).await {
            Ok(Ok((stream, _))) => {
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                    continue;
                };
                shared.stats.tcp_connections.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(connection(stream, Arc::clone(&shared), permit));
            }
            Ok(Err(error)) => return Err(error),
            Err(_) => {}
        }
    }
}

async fn connection(
    mut stream: TcpStream,
    shared: Arc<Shared>,
    _permit: tokio::sync::OwnedSemaphorePermit,
) {
    loop {
        let mut length = [0u8; 2];
        let read = tokio::time::timeout(IDLE, stream.read_exact(&mut length)).await;
        if !matches!(read, Ok(Ok(_))) {
            return;
        }
        let length = u16::from_be_bytes(length) as usize;
        if length > MAX_MESSAGE {
            return;
        }
        let mut body = vec![0u8; length];
        let read = tokio::time::timeout(IDLE, stream.read_exact(&mut body)).await;
        if !matches!(read, Ok(Ok(_))) {
            return;
        }
        shared.stats.tcp_queries.fetch_add(1, Ordering::Relaxed);
        let db = shared.current();
        let response = super::handle(&body, &db, true);
        if response.len() > MAX_MESSAGE {
            return;
        }
        let mut framed = Vec::with_capacity(response.len() + 2);
        framed.extend_from_slice(&(response.len() as u16).to_be_bytes());
        framed.extend_from_slice(&response);
        let write = tokio::time::timeout(IDLE, stream.write_all(&framed)).await;
        if !matches!(write, Ok(Ok(_))) {
            return;
        }
    }
}
