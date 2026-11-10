use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::{Datagram, UdpSocket};
use rt_ring::Reactor;

use crate::attr::{self, Attribute};
use crate::error::Error;
use crate::message::{self, Class, Message};

const INITIAL_RTO: Duration = Duration::from_millis(500);
const MAX_TRANSMISSIONS: u32 = 7;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(40);

/// Client configuration for a binding transaction.
#[derive(Clone, Debug)]
pub struct ClientOptions {
    pub username: Option<String>,
    pub password: Option<String>,
    pub software: Option<String>,
    pub fingerprint: bool,
    pub timeout: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            username: None,
            password: None,
            software: Some("jsrex".to_string()),
            fingerprint: true,
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

/// The result of a successful binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub mapped: SocketAddr,
    pub response_origin: Option<SocketAddr>,
    pub other_address: Option<SocketAddr>,
    pub software: Option<String>,
}

/// One step of a sans-I/O binding transaction.
#[derive(Debug)]
pub enum Progress {
    /// Not ours, or not terminal yet.
    Pending,
    /// Credentials changed (a 401 challenge); send the rebuilt request.
    Retry,
    /// A success response.
    Bound(Binding),
}

/// A binding transaction: builds requests, retries after a long-term
/// challenge, and validates the response.
pub struct BindingClient {
    options: ClientOptions,
    transaction_id: [u8; 12],
    key: Option<Vec<u8>>,
    username: Option<String>,
    realm: Option<String>,
    nonce: Option<String>,
    challenges: u8,
}

impl BindingClient {
    pub fn new(options: ClientOptions) -> Result<Self, Error> {
        let transaction_id = Message::transaction_id()?;
        let key = options.password.as_ref().map(|p| p.as_bytes().to_vec());
        let username = options.username.clone();
        Ok(Self {
            options,
            transaction_id,
            key,
            username,
            realm: None,
            nonce: None,
            challenges: 0,
        })
    }

    /// The request for the current credential state.
    pub fn request(&self) -> Result<Vec<u8>, Error> {
        let mut message = Message::new(
            message::method::BINDING,
            Class::Request,
            self.transaction_id,
        );
        if let Some(software) = &self.options.software {
            message
                .attributes
                .push(Attribute::Software(software.clone()));
        }
        if let Some(username) = &self.username {
            message
                .attributes
                .push(Attribute::Username(username.as_bytes().to_vec()));
        }
        if let Some(realm) = &self.realm {
            message.attributes.push(Attribute::Realm(realm.clone()));
        }
        if let Some(nonce) = &self.nonce {
            message.attributes.push(Attribute::Nonce(nonce.clone()));
        }
        message.encode_with(self.key.as_deref(), self.options.fingerprint)
    }

    /// Consume one datagram. Unrelated transaction ids are ignored.
    pub fn handle(&mut self, raw: &[u8]) -> Result<Progress, Error> {
        let message = match Message::decode(raw) {
            Ok(message) => message,
            Err(Error::BadCookie) | Err(Error::BadType) | Err(Error::UnknownRequired(_)) => {
                return Ok(Progress::Pending)
            }
            Err(e) => return Err(e),
        };
        if message.transaction_id != self.transaction_id
            || message.method != message::method::BINDING
        {
            return Ok(Progress::Pending);
        }
        if message.get(attr::FINGERPRINT).is_some() {
            message::verify_fingerprint(raw)?;
        }
        match message.class {
            Class::Success => self.success(raw, &message),
            Class::Error => self.failure(&message),
            _ => Ok(Progress::Pending),
        }
    }

    fn success(&self, raw: &[u8], message: &Message) -> Result<Progress, Error> {
        if let Some(key) = &self.key {
            if message.get(attr::MESSAGE_INTEGRITY).is_some() {
                message::verify_integrity(raw, key)?;
            }
        }
        let mapped = message
            .address(attr::XOR_MAPPED_ADDRESS)
            .or_else(|| message.address(attr::MAPPED_ADDRESS))
            .ok_or(Error::BadAttribute)?;
        Ok(Progress::Bound(Binding {
            mapped,
            response_origin: message.address(attr::RESPONSE_ORIGIN),
            other_address: message.address(attr::OTHER_ADDRESS),
            software: message.text(attr::SOFTWARE).map(str::to_owned),
        }))
    }

    fn failure(&mut self, message: &Message) -> Result<Progress, Error> {
        let (code, reason) = message.error().ok_or(Error::Unauthorized)?;
        let password = self.options.password.clone();
        let retryable = code == 401
            && self.challenges < 2
            && password.is_some()
            && message.text(attr::REALM).is_some()
            && message.text(attr::NONCE).is_some();
        if !retryable {
            return Err(Error::Response(code, reason));
        }
        let realm = message
            .text(attr::REALM)
            .ok_or(Error::Unauthorized)?
            .to_string();
        let nonce = message
            .text(attr::NONCE)
            .ok_or(Error::Unauthorized)?
            .to_string();
        let username = self.username.clone().ok_or(Error::Unauthorized)?;
        self.key = Some(message::long_term_key(
            &username,
            &realm,
            password.as_deref().unwrap_or_default(),
        ));
        self.realm = Some(realm);
        self.nonce = Some(nonce);
        self.challenges += 1;
        Ok(Progress::Retry)
    }
}

/// Bind a fresh UDP socket and run a STUN binding transaction against the
/// server. Retransmission starts at 500 ms and doubles; the whole exchange is
/// bounded by [`ClientOptions::timeout`].
pub async fn bind(
    reactor: Arc<Reactor>,
    server: SocketAddr,
    options: ClientOptions,
) -> Result<Binding, Error> {
    let local = if server.is_ipv4() {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)
    } else {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)
    };
    let mut socket = UdpSocket::bind(Arc::clone(&reactor), local, false)?;
    let mut client = BindingClient::new(options.clone())?;
    let deadline = Instant::now() + options.timeout;
    let mut rto = INITIAL_RTO;
    let mut transmissions = 0u32;
    loop {
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        let request = client.request()?;
        socket.send_to(&request, server).await?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let received = tokio::time::timeout(rto.min(remaining), socket.recv_from()).await;
        match received {
            Ok(Ok(datagram)) => {
                let raw = datagram_bytes(&reactor, &datagram).to_vec();
                reactor.release(datagram.buf);
                match client.handle(&raw)? {
                    Progress::Pending => {}
                    Progress::Retry => {
                        transmissions = 0;
                        rto = INITIAL_RTO;
                    }
                    Progress::Bound(binding) => return Ok(binding),
                }
            }
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => {
                transmissions += 1;
                if transmissions >= MAX_TRANSMISSIONS {
                    return Err(Error::Timeout);
                }
                rto *= 2;
            }
        }
    }
}

/// Send `request` and wait for a datagram with `transaction_id`, retransmitting
/// with exponential backoff. Used by the TURN client for every transaction.
pub(crate) async fn transact(
    reactor: &Reactor,
    socket: &mut UdpSocket,
    server: SocketAddr,
    request: &[u8],
    transaction_id: &[u8; 12],
    timeout: Duration,
) -> Result<Vec<u8>, Error> {
    let deadline = Instant::now() + timeout;
    let mut rto = INITIAL_RTO;
    let mut transmissions = 0u32;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Timeout);
        }
        socket.send_to(request, server).await?;
        let received = tokio::time::timeout(rto.min(remaining), socket.recv_from()).await;
        match received {
            Ok(Ok(datagram)) => {
                let raw = datagram_bytes(reactor, &datagram).to_vec();
                reactor.release(datagram.buf);
                if transaction_matches(&raw, transaction_id) {
                    return Ok(raw);
                }
            }
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => {
                transmissions += 1;
                if transmissions >= MAX_TRANSMISSIONS {
                    return Err(Error::Timeout);
                }
                rto *= 2;
            }
        }
    }
}

fn transaction_matches(raw: &[u8], transaction_id: &[u8; 12]) -> bool {
    Message::decode(raw)
        .map(|m| &m.transaction_id == transaction_id)
        .unwrap_or(false)
}

/// The payload bytes of a received datagram, borrowed from the receive arena.
pub(crate) fn datagram_bytes<'a>(reactor: &'a Reactor, datagram: &Datagram) -> &'a [u8] {
    let start = datagram.buf.offset as usize;
    let end = start + datagram.buf.len as usize;
    &reactor.arena(datagram.buf.arena)[start..end]
}
