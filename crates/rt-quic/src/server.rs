//! An HTTP/3 server on the reactor: bind UDP, drive QUIC + h3 per drain, stage
//! requests for JS, and send the handler's responses (ADR-0004).

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use rt_ring::Reactor;
use rt_signals::{CellId, Signals};

use crate::config;
use crate::drive::Driver;
use crate::types::{ResponseDescriptor, StagedRequest};

/// Concurrent request streams advertised to a peer (QUIC `initial_max_streams_bidi`).
pub const DEFAULT_MAX_CONCURRENT_STREAMS: u32 = 100;
/// Idle timeout before an inactive connection is reaped. RFC 9308 recommends 30s.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// How to bind an HTTP/3 server.
pub struct ServeConfig {
    bind: SocketAddr,
    cert: Vec<u8>,
    key: Vec<u8>,
    resolver: Option<Arc<dyn rustls::server::ResolvesServerCert>>,
    max_concurrent_streams: u32,
    idle_timeout: Duration,
    zero_rtt: bool,
}

impl ServeConfig {
    pub fn on_addr(bind: SocketAddr) -> Self {
        Self {
            bind,
            cert: Vec::new(),
            key: Vec::new(),
            resolver: None,
            max_concurrent_streams: DEFAULT_MAX_CONCURRENT_STREAMS,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            zero_rtt: false,
        }
    }

    /// Select the certificate per handshake by SNI instead of presenting one
    /// fixed identity. The resolver is shared, so its owner can swap the live
    /// set without rebinding or dropping connections.
    pub fn tls_resolver(mut self, resolver: Arc<dyn rustls::server::ResolvesServerCert>) -> Self {
        self.resolver = Some(resolver);
        self
    }

    /// An identity from PEM bytes (certificate chain + private key).
    pub fn tls(mut self, cert: impl Into<Vec<u8>>, key: impl Into<Vec<u8>>) -> Self {
        self.cert = cert.into();
        self.key = key.into();
        self
    }

    /// Advertise and enforce a concurrent bidirectional-stream limit.
    pub fn max_concurrent_streams(mut self, streams: u32) -> Self {
        self.max_concurrent_streams = streams.max(1);
        self
    }

    /// Reap a connection after this long with no activity.
    pub fn idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }

    /// Accept TLS 1.3 early data (0-RTT) from resuming clients. Off by default.
    pub fn zero_rtt(mut self, enabled: bool) -> Self {
        self.zero_rtt = enabled;
        self
    }
}

/// A bound HTTP/3 server. Tick it once per reactor drain (see `rt-core`'s
/// `drain_route`); stage requests with [`Server::dispatch`] and answer them with
/// [`Server::respond`].
pub struct Server {
    driver: Driver,
    cell: CellId,
    published: u32,
    max_concurrent_streams: u32,
}

/// Bind an HTTP/3 server on `reactor` and register its connection-count cell.
pub fn serve(
    reactor: Arc<Reactor>,
    config: ServeConfig,
    signals: &mut Signals,
) -> io::Result<Server> {
    let proto_config = config::server(
        &config.cert,
        &config.key,
        config.resolver,
        config.max_concurrent_streams,
        config.idle_timeout,
        config.zero_rtt,
    )?;
    let (driver, _side) = Driver::server(
        reactor,
        config.bind,
        proto_config,
        config.max_concurrent_streams,
    )?;
    let cell = signals.alloc(0u32);
    Ok(Server {
        driver,
        cell,
        published: 0,
        max_concurrent_streams: config.max_concurrent_streams,
    })
}

impl Server {
    pub fn local_addr(&self) -> SocketAddr {
        self.driver.local_addr()
    }

    pub fn connection_count_cell(&self) -> CellId {
        self.cell
    }

    pub fn connection_count(&self) -> u32 {
        self.driver.connection_count()
    }

    /// The current remote address of every live connection. A migrated
    /// connection reports its new address here.
    pub fn connection_remotes(&self) -> Vec<SocketAddr> {
        self.driver.peer_addresses()
    }

    /// The concurrent request-stream limit advertised to peers.
    pub fn max_concurrent_streams(&self) -> u32 {
        self.max_concurrent_streams
    }

    /// Run one tick for the completions a single reactor drain produced.
    pub fn tick(
        &mut self,
        signals: &mut Signals,
        completions: &[rt_ring::Completion],
    ) -> io::Result<()> {
        self.driver.tick(completions)?;
        let count = self.driver.connection_count();
        if count != self.published {
            signals.set(self.cell, count);
            self.published = count;
        }
        Ok(())
    }

    /// The requests read since the last call, in arrival order.
    pub fn dispatch(&mut self) -> Vec<StagedRequest> {
        self.driver.staged_requests()
    }

    /// Submit the JS handler's responses and flush their connection immediately,
    /// so a response leaves in the tick that produced it.
    pub fn respond(&mut self, descriptors: Vec<ResponseDescriptor>) {
        self.driver.respond(descriptors);
    }

    /// Graceful close: send HTTP/3 GOAWAY on every live connection and refuse new
    /// ones. The driver must keep being ticked until [`Server::is_closed`].
    pub fn shutdown(&mut self) {
        self.driver.shutdown();
    }

    /// Whether a shutdown has completed (every connection reaped).
    pub fn is_closed(&self) -> bool {
        self.driver.is_closed()
    }
}
