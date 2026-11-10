//! The per-tick driver: hand datagrams to `quinn-proto`, poll each connection's
//! h3 task, transmit, and fire timers — one reactor drain per call.
//!
//! `quinn-proto` is a sans-I/O state machine, so nothing here blocks or awaits.
//! The ring delivers a batch of datagrams ([`crate::endpoint`]), we feed them in,
//! poll the stored h3 tasks once, then drain `poll_transmit` out through the ring.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::rc::Rc;
use std::task::Context;
use std::time::Instant;

use bytes::BytesMut;
use quinn_proto::{
    ConnectionHandle, DatagramEvent, Endpoint as ProtoEndpoint, EndpointConfig, Event,
};

use crate::endpoint::UdpEndpoint;
use crate::h3_adapter::{ConnShared, QuicConn};
use crate::h3_driver::{run_client, run_server, ClientSide, ServerSide};
use crate::shutdown::Shutdown;
use crate::types::{FetchRequest, ResponseDescriptor, StagedRequest};
use crate::waker::TickWaker;

/// Reported when the client connection ends before an h3 response was read (a
/// rejected certificate, a lost handshake, a server that hung up).
const CLIENT_CLOSED: &str = "rt-quic: connection closed before a response";

enum Kind {
    Server(Rc<ServerSide>),
    Client(Rc<ClientSide>),
}

struct Conn {
    shared: Rc<RefCell<ConnShared>>,
    task: Pin<Box<dyn Future<Output = ()>>>,
    waker: TickWaker,
    shutdown: Shutdown,
    dead: bool,
}

/// A bound endpoint plus its live connections. One instance is a QUIC server or
/// client endpoint; both share this pump.
pub(crate) struct Driver {
    endpoint: UdpEndpoint,
    proto: ProtoEndpoint,
    kind: Kind,
    conns: HashMap<ConnectionHandle, Conn>,
    now: Instant,
    scratch: Vec<u8>,
    tx_buf: Vec<u8>,
    max_concurrent: usize,
    shutting_down: bool,
}

impl Driver {
    pub(crate) fn server(
        reactor: std::sync::Arc<rt_ring::Reactor>,
        addr: SocketAddr,
        config: quinn_proto::ServerConfig,
        max_concurrent: u32,
    ) -> io::Result<(Self, Rc<ServerSide>)> {
        let endpoint = UdpEndpoint::bind(reactor, addr)?;
        let proto = ProtoEndpoint::new(
            std::sync::Arc::new(EndpointConfig::default()),
            Some(std::sync::Arc::new(config)),
            false,
            None,
        );
        let side = Rc::new(ServerSide::new(TickWaker::new()));
        Ok((
            Self::assemble(
                endpoint,
                proto,
                Kind::Server(Rc::clone(&side)),
                max_concurrent.max(1) as usize,
            ),
            side,
        ))
    }

    pub(crate) fn client(
        reactor: std::sync::Arc<rt_ring::Reactor>,
        addr: SocketAddr,
        config: quinn_proto::ClientConfig,
        remote: SocketAddr,
        server_name: &str,
        request: FetchRequest,
    ) -> io::Result<(Self, Rc<ClientSide>)> {
        let endpoint = UdpEndpoint::bind(reactor, addr)?;
        let mut proto = ProtoEndpoint::new(
            std::sync::Arc::new(EndpointConfig::default()),
            None,
            false,
            None,
        );
        let now = Instant::now();
        let (handle, connection) = proto
            .connect(now, config, remote, server_name)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let side = Rc::new(ClientSide::new(request));
        let adapter = QuicConn::new(connection, now, TickWaker::new());
        let shared = adapter.shared();
        let waker = adapter.waker().clone();
        let task: Pin<Box<dyn Future<Output = ()>>> =
            Box::pin(run_client(adapter, Rc::clone(&side)));
        let mut driver = Self::assemble(endpoint, proto, Kind::Client(Rc::clone(&side)), 1);
        driver.conns.insert(
            handle,
            Conn {
                shared,
                task,
                waker,
                shutdown: Shutdown::new(),
                dead: false,
            },
        );
        Ok((driver, side))
    }

    fn assemble(
        endpoint: UdpEndpoint,
        proto: ProtoEndpoint,
        kind: Kind,
        max_concurrent: usize,
    ) -> Self {
        Self {
            endpoint,
            proto,
            kind,
            conns: HashMap::new(),
            now: Instant::now(),
            scratch: Vec::new(),
            tx_buf: Vec::new(),
            max_concurrent,
            shutting_down: false,
        }
    }

    pub(crate) fn local_addr(&self) -> SocketAddr {
        self.endpoint.local_addr()
    }

    pub(crate) fn connection_count(&self) -> u32 {
        self.conns.len() as u32
    }

    pub(crate) fn peer_addresses(&self) -> Vec<SocketAddr> {
        self.conns
            .values()
            .map(|conn| conn.shared.borrow().conn.remote_address())
            .collect()
    }

    pub(crate) fn zero_rtt_attempted(&self) -> bool {
        self.client_connection()
            .map(|conn| conn.shared.borrow().conn.has_0rtt())
            .unwrap_or(false)
    }

    pub(crate) fn zero_rtt_accepted(&self) -> bool {
        self.client_connection()
            .map(|conn| conn.shared.borrow().conn.accepted_0rtt())
            .unwrap_or(false)
    }

    fn client_connection(&self) -> Option<&Conn> {
        match &self.kind {
            Kind::Client(_) => self.conns.values().next(),
            Kind::Server(_) => None,
        }
    }

    pub(crate) fn ping(&mut self) -> bool {
        let Some(conn) = self.client_connection() else {
            return false;
        };
        conn.shared.borrow_mut().conn.ping();
        conn.waker.mark();
        true
    }

    /// Stop accepting new connections and ask every live h3 task to send GOAWAY.
    pub(crate) fn shutdown(&mut self) {
        self.shutting_down = true;
        for conn in self.conns.values() {
            conn.shutdown.trigger();
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.shutting_down && self.conns.is_empty()
    }

    pub(crate) fn staged_requests(&self) -> Vec<StagedRequest> {
        match &self.kind {
            Kind::Server(side) => side.take_requests(),
            Kind::Client(_) => Vec::new(),
        }
    }

    pub(crate) fn respond(&mut self, descriptors: Vec<ResponseDescriptor>) {
        let Kind::Server(side) = &self.kind else {
            return;
        };
        if descriptors.is_empty() {
            return;
        }
        for desc in descriptors {
            side.respond(desc);
        }
        self.poll_tasks();
        let _ = self.transmit();
        self.reap();
    }

    /// One tick: route completions, feed datagrams, poll tasks, transmit, timers.
    pub(crate) fn tick(&mut self, completions: &[rt_ring::Completion]) -> io::Result<()> {
        self.now = Instant::now();
        let _ = self.endpoint.tick(completions);
        while let Some((bytes, from)) = self.endpoint.next_datagram() {
            self.route_datagram(from, bytes)?;
        }
        self.fire_timers();
        self.publish_zero_rtt();
        self.poll_tasks();
        self.transmit()?;
        self.reap();
        Ok(())
    }

    fn publish_zero_rtt(&self) {
        let Kind::Client(side) = &self.kind else {
            return;
        };
        let Some(conn) = self.conns.values().next() else {
            return;
        };
        let (attempted, accepted) = {
            let shared = conn.shared.borrow();
            (shared.conn.has_0rtt(), shared.conn.accepted_0rtt())
        };
        side.set_zero_rtt(attempted, accepted);
    }

    fn route_datagram(&mut self, from: SocketAddr, bytes: BytesMut) -> io::Result<()> {
        let now = self.now;
        let event = self
            .proto
            .handle(now, from, None, None, bytes, &mut self.scratch);
        match event {
            Some(DatagramEvent::ConnectionEvent(handle, ev)) => {
                self.route(handle, ev);
                Ok(())
            }
            Some(DatagramEvent::NewConnection(incoming)) => self.accept(incoming),
            Some(DatagramEvent::Response(transmit)) => {
                if transmit.size > 0 {
                    let dest = transmit.destination;
                    self.endpoint.send(dest, &self.scratch[..transmit.size])?;
                }
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn route(&mut self, handle: ConnectionHandle, ev: quinn_proto::ConnectionEvent) {
        if let Some(conn) = self.conns.get(&handle) {
            conn.shared.borrow_mut().conn.handle_event(ev);
            conn.waker.mark();
        }
        self.drain_endpoint_events(handle);
    }

    fn accept(&mut self, incoming: quinn_proto::Incoming) -> io::Result<()> {
        let Kind::Server(side) = &self.kind else {
            self.proto.ignore(incoming);
            return Ok(());
        };
        if self.shutting_down {
            self.proto.ignore(incoming);
            return Ok(());
        }
        let now = self.now;
        let accepted = self
            .proto
            .accept(incoming, now, &mut self.scratch, None)
            .map_err(|e| io::Error::other(format!("{e:?}")))?;
        let (handle, connection) = accepted;
        let adapter = QuicConn::new(connection, now, TickWaker::new());
        let shared = adapter.shared();
        let waker = adapter.waker().clone();
        let shutdown = Shutdown::new();
        let task: Pin<Box<dyn Future<Output = ()>>> = Box::pin(run_server(
            adapter,
            Rc::clone(side),
            shutdown.clone(),
            self.max_concurrent,
        ));
        self.conns.insert(
            handle,
            Conn {
                shared,
                task,
                waker,
                shutdown,
                dead: false,
            },
        );
        Ok(())
    }

    fn drain_endpoint_events(&mut self, handle: ConnectionHandle) {
        loop {
            let ev = match self.conns.get(&handle) {
                Some(conn) => conn.shared.borrow_mut().conn.poll_endpoint_events(),
                None => return,
            };
            let Some(ev) = ev else { return };
            if let Some(conn_ev) = self.proto.handle_event(handle, ev) {
                if let Some(conn) = self.conns.get(&handle) {
                    conn.shared.borrow_mut().conn.handle_event(conn_ev);
                }
            }
        }
    }

    fn fire_timers(&mut self) {
        let now = self.now;
        let handles: Vec<ConnectionHandle> = self.conns.keys().copied().collect();
        for handle in handles {
            let due = match self.conns.get(&handle) {
                Some(conn) => {
                    let mut s = conn.shared.borrow_mut();
                    matches!(s.conn.poll_timeout(), Some(t) if t <= now)
                }
                None => false,
            };
            if !due {
                continue;
            }
            if let Some(conn) = self.conns.get(&handle) {
                conn.shared.borrow_mut().conn.handle_timeout(now);
                conn.waker.mark();
            }
            self.drain_endpoint_events(handle);
        }
    }

    fn poll_tasks(&mut self) {
        let handles: Vec<ConnectionHandle> = self.conns.keys().copied().collect();
        for handle in handles {
            let Some(conn) = self.conns.get_mut(&handle) else {
                continue;
            };
            if conn.waker.take_dirty() {
                let waker = conn.waker.waker();
                let mut cx = Context::from_waker(&waker);
                if conn.task.as_mut().poll(&mut cx).is_ready() {
                    conn.dead = true;
                }
            }
            if self.conn_closed(handle) {
                if let Some(conn) = self.conns.get_mut(&handle) {
                    conn.dead = true;
                }
            }
        }
    }

    fn conn_closed(&self, handle: ConnectionHandle) -> bool {
        let Some(conn) = self.conns.get(&handle) else {
            return true;
        };
        loop {
            let event = conn.shared.borrow_mut().conn.poll();
            match event {
                Some(Event::ConnectionLost { .. }) => return true,
                Some(_) => continue,
                None => return conn.shared.borrow().conn.is_drained(),
            }
        }
    }

    fn transmit(&mut self) -> io::Result<()> {
        let handles: Vec<ConnectionHandle> = self.conns.keys().copied().collect();
        for &handle in &handles {
            self.transmit_conn(handle)?;
        }
        for handle in handles {
            self.drain_endpoint_events(handle);
        }
        Ok(())
    }

    fn transmit_conn(&mut self, handle: ConnectionHandle) -> io::Result<()> {
        loop {
            if !self.endpoint.can_send() {
                return Ok(());
            }
            let now = self.now;
            self.tx_buf.clear();
            let transmit = match self.conns.get(&handle) {
                Some(conn) => conn
                    .shared
                    .borrow_mut()
                    .conn
                    .poll_transmit(now, 1, &mut self.tx_buf),
                None => return Ok(()),
            };
            let Some(t) = transmit else {
                return Ok(());
            };
            if t.size == 0 {
                return Ok(());
            }
            self.endpoint.send(t.destination, &self.tx_buf[..t.size])?;
        }
    }

    fn reap(&mut self) {
        self.conns.retain(|_, conn| !conn.dead);
        if let Kind::Client(side) = &self.kind {
            if self.conns.is_empty() {
                side.fail(CLIENT_CLOSED);
            }
        }
    }
}
