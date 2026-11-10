//! Raw HTTP/1.1 upgrade splicing.
//!
//! A request may answer `101 Switching Protocols` for a protocol the server
//! does not speak (Tailscale's `tailscale-control-protocol`). The connection's
//! decrypted byte stream is then opaque: it is relayed verbatim to a local TCP
//! upstream and back. Relaying runs on two blocking threads over std sockets;
//! the engine only moves bytes between those channels and the TLS transport on
//! its own tick, so a stalled upstream never blocks the reactor.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, TryRecvError};
use std::sync::Arc;
use std::thread;

use rt_net::Response;
use rt_ring::Reactor;

use super::tx::write_plaintext;
use super::{note_output, BodySource, Conn, ConnId, Server, StagedRequest, TickReport, TunnelSub};

const READ_CHUNK: usize = 16 * 1024;
/// Plaintext handed to one connection's transport per tick, so a fast upstream
/// cannot balloon a slow client's output queue.
const RELAY_BUDGET: usize = 64 * 1024;

impl Server {
    /// Splice the pending upgrade on `cid` to `target`. The request's staged
    /// entry is replayed upstream and consumed here, exactly like a WebSocket
    /// upgrade, so `respond` never sees it. The upstream's own response head
    /// (the `101`) is relayed verbatim, so the client sees the real answer.
    pub fn start_tunnel(&mut self, cid: ConnId, target: &str) -> io::Result<()> {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Err(unknown_conn(cid));
        };
        let staged = self.take_pending_request(cid);
        let upstream = match TcpStream::connect(target) {
            Ok(stream) => stream,
            Err(error) => {
                let response = Response::with_body(502, "bad gateway\n");
                let _ = self.enqueue_response(&mut conn, &response);
                conn.close_after_flush = true;
                self.conns.insert(cid, conn);
                let _ = self.flush_conn(cid);
                return Err(error);
            }
        };
        let reader = upstream.try_clone()?;
        let stop = upstream.try_clone()?;
        let _ = upstream.set_nodelay(true);
        let (to_upstream, upstream_rx) = channel::<Vec<u8>>();
        let (upstream_tx, from_upstream) = channel::<Vec<u8>>();
        spawn_writer(upstream, upstream_rx);
        spawn_reader(reader, upstream_tx, Arc::clone(&self.reactor));

        let head = staged
            .map(|request| request_bytes(&self.reactor, &request))
            .unwrap_or_default();
        if !head.is_empty() {
            let _ = to_upstream.send(head);
        }
        let buffered = std::mem::take(&mut conn.inbuf);
        if !buffered.is_empty() {
            let _ = to_upstream.send(buffered);
        }
        conn.tunnel = Some(TunnelSub {
            stop,
            to_upstream: Some(to_upstream),
            from_upstream,
        });
        self.tunnel_active = true;
        self.conns.insert(cid, conn);
        self.flush_conn(cid)
    }

    /// Relay the connection's decrypted bytes to the upstream.
    pub(crate) fn pump_tunnel(&mut self, conn: &mut Conn) -> io::Result<()> {
        let slot = conn.rx_slot;
        let read = {
            let buf = self.plain.slot_mut(slot);
            self.read_plain(conn, buf)?
        };
        if read > 0 {
            if read == self.plain.slot_size() || !conn.cipher.is_empty() {
                self.mark_repump(conn);
            }
            let bytes = self.plain.slot_mut(slot)[..read].to_vec();
            if let Some(tx) = conn.tunnel.as_ref().and_then(|t| t.to_upstream.as_ref()) {
                let _ = tx.send(bytes);
            }
        } else if conn.read_closed {
            if let Some(tunnel) = conn.tunnel.as_mut() {
                tunnel.to_upstream = None;
            }
        }
        Ok(())
    }

    /// Move bytes produced by the upstream onto the transport, once per tick.
    pub(crate) fn flush_tunnels(&mut self, report: &mut TickReport) {
        if !self.tunnel_active {
            return;
        }
        let mut active = false;
        let mut more = false;
        let mut failed = Vec::new();
        {
            let Server { conns, flushq, .. } = self;
            for (cid, conn) in conns.iter_mut() {
                let Some(tunnel) = conn.tunnel.take() else {
                    continue;
                };
                active = true;
                let mut budget = RELAY_BUDGET;
                loop {
                    match tunnel.from_upstream.try_recv() {
                        Ok(bytes) => {
                            if write_plaintext(conn, &bytes).is_err() {
                                failed.push(*cid);
                                break;
                            }
                            note_output(flushq, conn);
                            match budget.checked_sub(bytes.len()) {
                                Some(left) => budget = left,
                                None => {
                                    more = true;
                                    break;
                                }
                            }
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            conn.close_after_flush = true;
                            break;
                        }
                    }
                }
                conn.tunnel = Some(tunnel);
            }
        }
        for cid in failed {
            self.fail_conn(cid, report);
        }
        self.tunnel_active = active;
        if more {
            self.reactor.wake();
        }
    }
}

fn spawn_writer(mut stream: TcpStream, chunks: std::sync::mpsc::Receiver<Vec<u8>>) {
    let spawned = thread::Builder::new()
        .name("jsrex-tunnel-out".into())
        .spawn(move || {
            for chunk in chunks {
                if stream.write_all(&chunk).is_err() {
                    return;
                }
            }
            let _ = stream.shutdown(std::net::Shutdown::Write);
        });
    if spawned.is_err() {
        // No thread means no relay; the caller's connection is closed by the
        // receiver being dropped when the tunnel is torn down.
    }
}

fn spawn_reader(
    mut stream: TcpStream,
    chunks: std::sync::mpsc::Sender<Vec<u8>>,
    reactor: Arc<Reactor>,
) {
    let spawned = thread::Builder::new()
        .name("jsrex-tunnel-in".into())
        .spawn(move || {
            let mut buf = vec![0u8; READ_CHUNK];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if chunks.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                        reactor.wake();
                    }
                }
            }
            drop(chunks);
            reactor.wake();
        });
    if spawned.is_err() {
        // The channel closes; the engine closes the spliced connection.
    }
}

/// Rebuild the request line, headers and any body the HTTP parser consumed, so
/// the upstream sees the upgrade request exactly once.
fn request_bytes(reactor: &Reactor, request: &StagedRequest) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    match request.raw_head {
        // The fast path kept the head in the plaintext arena; forward it verbatim.
        Some(buf) => {
            let arena = reactor.arena(buf.arena);
            let start = buf.offset as usize;
            let end = (start + buf.len as usize).min(arena.len());
            out.extend_from_slice(&arena[start..end]);
        }
        None => {
            out.extend_from_slice(request.method.as_bytes());
            out.push(b' ');
            out.extend_from_slice(request.url.as_bytes());
            out.extend_from_slice(b" HTTP/1.1\r\n");
            for (name, value) in &request.headers {
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(b": ");
                out.extend_from_slice(value.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            out.extend_from_slice(b"\r\n");
        }
    }
    match &request.body {
        BodySource::Empty => {}
        BodySource::Owned(bytes) => out.extend_from_slice(bytes),
        BodySource::Ref(buf) => {
            let arena = reactor.arena(buf.arena);
            let start = buf.offset as usize;
            let end = start + buf.len as usize;
            out.extend_from_slice(&arena[start..end]);
        }
    }
    out
}

fn unknown_conn(cid: ConnId) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt-http: no connection {cid}"),
    )
}
