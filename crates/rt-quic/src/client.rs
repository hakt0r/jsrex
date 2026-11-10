//! An HTTP/3 client: connect, send one request, collect the response (ADR-0004).

use std::io;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use quinn_proto::ClientConfig as QuicClient;
use rt_ring::Reactor;

use crate::config;
use crate::drive::Driver;
use crate::h3_driver::ClientSide;
use crate::types::{FetchRequest, FetchResponse};

/// Default per-request budget covering the handshake, send, and recv. Matches
/// `rt-net`'s `DEFAULT_TIMEOUT`; the tick reaps a request that overruns it.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Client policy: how the server is verified and how long a request may run.
/// `Default` is **secure** — Mozilla roots, name checked, 30s budget.
pub struct ClientOptions {
    /// A PEM CA bundle to trust instead of the Mozilla roots. `None` uses them.
    pub ca_pem: Option<Vec<u8>>,
    /// Accept any server certificate (loopback/self-signed dev only).
    pub insecure: bool,
    /// The deadline after which the request is reaped.
    pub timeout: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            ca_pem: None,
            insecure: false,
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

/// A reusable client TLS session. Hold one across connections to keep rustls's
/// session-ticket cache; `early_data` opts into 0-RTT on resumed sessions.
pub struct ClientSession {
    tls: Arc<rustls::ClientConfig>,
    early_data: bool,
}

impl ClientSession {
    pub fn new(ca_pem: Option<Vec<u8>>, insecure: bool, early_data: bool) -> io::Result<Self> {
        let tls = config::client_tls(ca_pem.as_deref(), insecure, early_data)?;
        Ok(Self { tls, early_data })
    }

    fn early_data(&self) -> bool {
        self.early_data
    }

    fn quic_config(&self) -> io::Result<QuicClient> {
        config::client_config(&self.tls)
    }
}

struct RetryPlan {
    reactor: Arc<Reactor>,
    remote: SocketAddr,
    server_name: String,
    request: FetchRequest,
    ca_pem: Option<Vec<u8>>,
    insecure: bool,
}

/// A live client connection to one server, driven per drain.
pub struct Client {
    driver: Driver,
    side: Rc<ClientSide>,
    deadline: Instant,
    retry: Option<RetryPlan>,
}

impl Client {
    /// Dial `remote` (presenting `server_name` in SNI) and stage `request`.
    pub fn connect(
        reactor: Arc<Reactor>,
        remote: SocketAddr,
        server_name: &str,
        request: FetchRequest,
        options: ClientOptions,
    ) -> io::Result<Self> {
        let session = ClientSession::new(options.ca_pem.clone(), options.insecure, false)?;
        Self::with_session(
            reactor,
            remote,
            server_name,
            request,
            options.timeout,
            Arc::new(session),
            None,
        )
    }

    /// Dial with a reusable [`ClientSession`], enabling 0-RTT when the session
    /// was created with `early_data` and holds a ticket for the server.
    pub fn connect_with_session(
        reactor: Arc<Reactor>,
        remote: SocketAddr,
        server_name: &str,
        request: FetchRequest,
        options: ClientOptions,
        session: Arc<ClientSession>,
    ) -> io::Result<Self> {
        let retry = session.early_data().then(|| RetryPlan {
            reactor: Arc::clone(&reactor),
            remote,
            server_name: server_name.to_string(),
            request: request.clone(),
            ca_pem: options.ca_pem.clone(),
            insecure: options.insecure,
        });
        Self::with_session(
            reactor,
            remote,
            server_name,
            request,
            options.timeout,
            session,
            retry,
        )
    }

    fn with_session(
        reactor: Arc<Reactor>,
        remote: SocketAddr,
        server_name: &str,
        request: FetchRequest,
        timeout: Duration,
        session: Arc<ClientSession>,
        retry: Option<RetryPlan>,
    ) -> io::Result<Self> {
        let config = session.quic_config()?;
        let bind = SocketAddr::from(([127, 0, 0, 1], 0));
        let (driver, side) = Driver::client(reactor, bind, config, remote, server_name, request)?;
        side.set_zero_rtt(driver.zero_rtt_attempted(), driver.zero_rtt_accepted());
        let retry = retry.filter(|_| side.zero_rtt_attempted());
        Ok(Self {
            driver,
            side,
            deadline: Instant::now() + timeout,
            retry,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.driver.local_addr()
    }

    /// Run one tick for a single reactor drain.
    pub fn tick(&mut self, completions: &[rt_ring::Completion]) -> io::Result<()> {
        self.driver.tick(completions)?;
        self.settle_retry()
    }

    /// Keep the retry plan only while the 0-RTT attempt is undecided: drop it
    /// once the data is accepted, consume it if the server rejects it. Holding
    /// it past either outcome would pin a whole request for the client's life.
    fn settle_retry(&mut self) -> io::Result<()> {
        if self.side.zero_rtt_accepted() {
            self.retry = None;
            return Ok(());
        }
        if !self.side.failed() {
            return Ok(());
        }
        let Some(plan) = self.retry.take() else {
            return Ok(());
        };
        self.side.take_result();
        self.reconnect(plan)
    }

    fn reconnect(&mut self, plan: RetryPlan) -> io::Result<()> {
        let session = ClientSession::new(plan.ca_pem, plan.insecure, false)?;
        let config = session.quic_config()?;
        let bind = SocketAddr::from(([127, 0, 0, 1], 0));
        let (driver, side) = Driver::client(
            plan.reactor,
            bind,
            config,
            plan.remote,
            &plan.server_name,
            plan.request,
        )?;
        side.set_zero_rtt(false, false);
        self.driver = driver;
        self.side = side;
        Ok(())
    }

    /// Whether the request has outlived its budget. The tick loop reaps it.
    pub fn timed_out(&self) -> bool {
        Instant::now() >= self.deadline
    }

    /// The response, once the request has completed.
    pub fn take_result(&self) -> Option<Result<FetchResponse, String>> {
        self.side.take_result()
    }

    /// Received header blocks that referenced the peer's QPACK dynamic table.
    pub fn dynamic_table_blocks(&self) -> u64 {
        self.side.dynamic_blocks()
    }

    /// Whether a resumption ticket let this connection send 0-RTT data.
    pub fn zero_rtt_attempted(&self) -> bool {
        self.side.zero_rtt_attempted()
    }

    /// Whether the server accepted the 0-RTT data (meaningful after handshake).
    pub fn zero_rtt_accepted(&self) -> bool {
        self.side.zero_rtt_accepted()
    }

    /// Queue a packet on the connection; the next tick transmits it.
    pub fn ping(&mut self) -> bool {
        self.driver.ping()
    }
}

/// Perform one HTTP/3 request/response, driving the reactor itself. Convenience
/// for callers that own the reactor (tests, the engine's fetch op).
pub async fn fetch(
    reactor: Arc<Reactor>,
    remote: SocketAddr,
    server_name: &str,
    request: FetchRequest,
    options: ClientOptions,
) -> io::Result<FetchResponse> {
    let mut client = Client::connect(Arc::clone(&reactor), remote, server_name, request, options)?;
    let mut completions = Vec::new();
    loop {
        if let Some(result) = client.take_result() {
            return result.map_err(io::Error::other);
        }
        if client.timed_out() {
            return Err(timed_out());
        }
        completions.clear();
        reactor.drain(&mut completions);
        client.tick(&completions)?;
        if let Some(result) = client.take_result() {
            return result.map_err(io::Error::other);
        }
        reactor.wait(Duration::from_millis(2)).await?;
    }
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "rt-quic fetch: timed out")
}
