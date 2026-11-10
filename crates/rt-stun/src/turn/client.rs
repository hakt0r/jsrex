use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::UdpSocket;
use rt_ring::Reactor;

use crate::attr::{self, Attribute};
use crate::client::{datagram_bytes, transact};
use crate::error::Error;
use crate::message::{self, Class, Message};
use crate::turn::{
    CHANNEL_LIFETIME, DEFAULT_LIFETIME, FIRST_CHANNEL, LAST_CHANNEL, PERMISSION_LIFETIME,
    TRANSPORT_UDP,
};

/// Client configuration for an allocation.
#[derive(Clone, Debug)]
pub struct TurnConfig {
    pub server: SocketAddr,
    pub username: String,
    pub password: String,
    pub software: Option<String>,
    pub fingerprint: bool,
    pub timeout: Duration,
}

impl TurnConfig {
    pub fn new(
        server: SocketAddr,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            server,
            username: username.into(),
            password: password.into(),
            software: Some("jsrex".to_string()),
            fingerprint: true,
            timeout: Duration::from_secs(40),
        }
    }
}

/// A live UDP allocation.
pub struct TurnAllocation {
    pub relayed: SocketAddr,
    pub mapped: SocketAddr,
    pub lifetime: Duration,
    reactor: Arc<Reactor>,
    socket: UdpSocket,
    server: SocketAddr,
    username: String,
    password: String,
    realm: Option<String>,
    nonce: Option<String>,
    key: Option<Vec<u8>>,
    software: Option<String>,
    fingerprint: bool,
    timeout: Duration,
    permissions: HashMap<IpAddr, Instant>,
    channels: HashMap<u16, SocketAddr>,
    peer_channels: HashMap<SocketAddr, u16>,
    next_channel: u16,
}

/// Allocate a UDP relay on `config.server` using long-term credentials.
pub async fn allocate(reactor: Arc<Reactor>, config: TurnConfig) -> Result<TurnAllocation, Error> {
    let local = if config.server.is_ipv4() {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)
    } else {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)
    };
    let socket = UdpSocket::bind(Arc::clone(&reactor), local, false)?;
    let mut allocation = TurnAllocation {
        relayed: local,
        mapped: local,
        lifetime: Duration::from_secs(DEFAULT_LIFETIME as u64),
        reactor,
        socket,
        server: config.server,
        username: config.username,
        password: config.password,
        realm: None,
        nonce: None,
        key: None,
        software: config.software,
        fingerprint: config.fingerprint,
        timeout: config.timeout,
        permissions: HashMap::new(),
        channels: HashMap::new(),
        peer_channels: HashMap::new(),
        next_channel: FIRST_CHANNEL,
    };
    let attrs = vec![
        Attribute::RequestedTransport(TRANSPORT_UDP),
        Attribute::Lifetime(DEFAULT_LIFETIME),
    ];
    let response = allocation.request(message::method::ALLOCATE, attrs).await?;
    allocation.relayed = response
        .address(attr::XOR_RELAYED_ADDRESS)
        .ok_or(Error::BadAttribute)?;
    allocation.mapped = response
        .address(attr::XOR_MAPPED_ADDRESS)
        .ok_or(Error::BadAttribute)?;
    if let Some(Attribute::Lifetime(seconds)) = response.get(attr::LIFETIME) {
        allocation.lifetime = Duration::from_secs(*seconds as u64);
    }
    Ok(allocation)
}

impl TurnAllocation {
    pub fn local_addr(&self) -> SocketAddr {
        self.socket.local_addr()
    }

    pub fn cancel_token(&self) -> Arc<rt_net::CancelToken> {
        self.socket.cancel_token()
    }

    /// Refresh the allocation; a zero lifetime deallocates it on the server.
    pub async fn refresh(&mut self, lifetime: Duration) -> Result<(), Error> {
        let seconds = lifetime.as_secs().min(u32::MAX as u64) as u32;
        let response = self
            .request(message::method::REFRESH, vec![Attribute::Lifetime(seconds)])
            .await?;
        if let Some(Attribute::Lifetime(actual)) = response.get(attr::LIFETIME) {
            self.lifetime = Duration::from_secs(*actual as u64);
        } else {
            self.lifetime = lifetime;
        }
        Ok(())
    }

    /// Install a permission for `peer` (five minutes, per RFC 5766).
    pub async fn create_permission(&mut self, peer: SocketAddr) -> Result<(), Error> {
        let response = self
            .request(
                message::method::CREATE_PERMISSION,
                vec![Attribute::XorPeerAddress(peer)],
            )
            .await?;
        let _ = response;
        self.permissions.insert(
            peer.ip(),
            Instant::now() + Duration::from_secs(PERMISSION_LIFETIME as u64),
        );
        Ok(())
    }

    /// Bind `peer` to a channel and return the channel number.
    pub async fn channel_bind(&mut self, peer: SocketAddr) -> Result<u16, Error> {
        if !self.permitted(peer.ip()) {
            self.create_permission(peer).await?;
        }
        if let Some(channel) = self.peer_channels.get(&peer) {
            return Ok(*channel);
        }
        let channel = self.next_channel;
        if channel > LAST_CHANNEL {
            return Err(Error::State("turn: channel numbers exhausted".to_string()));
        }
        let attrs = vec![
            Attribute::ChannelNumber(channel),
            Attribute::XorPeerAddress(peer),
        ];
        let response = self.request(message::method::CHANNEL_BIND, attrs).await?;
        let _ = response;
        self.next_channel += 1;
        self.channels.insert(channel, peer);
        self.peer_channels.insert(peer, channel);
        self.permissions.insert(
            peer.ip(),
            Instant::now() + Duration::from_secs(CHANNEL_LIFETIME as u64),
        );
        Ok(channel)
    }

    /// Send `data` to `peer`, creating a permission on demand and using the
    /// bound channel when there is one.
    pub async fn send_to(&mut self, peer: SocketAddr, data: &[u8]) -> Result<(), Error> {
        if !self.permitted(peer.ip()) {
            self.create_permission(peer).await?;
        }
        if let Some(channel) = self.peer_channels.get(&peer).copied() {
            let frame = channel_data(channel, data);
            self.socket.send_to(&frame, self.server).await?;
            return Ok(());
        }
        let txid = Message::transaction_id()?;
        let mut indication = Message::new(message::method::SEND, Class::Indication, txid);
        if let Some(software) = &self.software {
            indication
                .attributes
                .push(Attribute::Software(software.clone()));
        }
        indication.attributes.push(Attribute::XorPeerAddress(peer));
        indication.attributes.push(Attribute::Data(data.to_vec()));
        let raw = indication.encode_with(self.key.as_deref(), self.fingerprint)?;
        self.socket.send_to(&raw, self.server).await?;
        Ok(())
    }

    /// Receive one relayed datagram. Server responses that arrive while waiting
    /// for data are ignored.
    pub async fn recv_from(&mut self) -> Result<(SocketAddr, Vec<u8>), Error> {
        loop {
            let datagram = self.socket.recv_from().await?;
            let from_server = datagram.from;
            let raw = datagram_bytes(&self.reactor, &datagram).to_vec();
            self.reactor.release(datagram.buf);
            if from_server != self.server {
                continue;
            }
            if let Some((channel, payload)) = parse_channel_data(&raw) {
                if let Some(peer) = self.channels.get(&channel) {
                    return Ok((*peer, payload));
                }
                continue;
            }
            let Ok(message) = Message::decode(&raw) else {
                continue;
            };
            if message.method == message::method::DATA && message.class == Class::Indication {
                let peer = message
                    .address(attr::XOR_PEER_ADDRESS)
                    .ok_or(Error::BadAttribute)?;
                let payload = match message.get(attr::DATA) {
                    Some(Attribute::Data(data)) => data.clone(),
                    _ => Vec::new(),
                };
                return Ok((peer, payload));
            }
        }
    }

    /// Deallocate: a REFRESH with lifetime zero, then drop the socket. Bounded
    /// so an unreachable server cannot stall teardown.
    pub async fn close(&mut self) {
        let timeout = self.timeout;
        self.timeout = Duration::from_secs(2);
        let _ = self.refresh(Duration::ZERO).await;
        self.timeout = timeout;
    }

    fn permitted(&self, ip: IpAddr) -> bool {
        self.permissions
            .get(&ip)
            .is_some_and(|expiry| *expiry > Instant::now())
    }

    async fn request(&mut self, method: u16, attrs: Vec<Attribute>) -> Result<Message, Error> {
        for attempt in 0..2 {
            let txid = Message::transaction_id()?;
            let mut message = Message::new(method, Class::Request, txid);
            if let Some(software) = &self.software {
                message
                    .attributes
                    .push(Attribute::Software(software.clone()));
            }
            if self.key.is_some() {
                message
                    .attributes
                    .push(Attribute::Username(self.username.as_bytes().to_vec()));
            }
            if let Some(realm) = &self.realm {
                message.attributes.push(Attribute::Realm(realm.clone()));
            }
            if let Some(nonce) = &self.nonce {
                message.attributes.push(Attribute::Nonce(nonce.clone()));
            }
            message.attributes.extend(attrs.clone());
            let raw = message.encode_with(self.key.as_deref(), self.fingerprint)?;
            let received = transact(
                &self.reactor,
                &mut self.socket,
                self.server,
                &raw,
                &txid,
                self.timeout,
            )
            .await?;
            let response = Message::decode(&received)?;
            if response.get(attr::FINGERPRINT).is_some() {
                message::verify_fingerprint(&received)?;
            }
            match response.class {
                Class::Success => {
                    if let Some(key) = &self.key {
                        if response.get(attr::MESSAGE_INTEGRITY).is_some() {
                            message::verify_integrity(&received, key)?;
                        }
                    }
                    return Ok(response);
                }
                Class::Error => {
                    let (code, reason) = response.error().unwrap_or((400, String::new()));
                    let challenged = code == 401 && attempt == 0;
                    let realm = response.text(attr::REALM).map(str::to_owned);
                    let nonce = response.text(attr::NONCE).map(str::to_owned);
                    match (challenged, realm, nonce) {
                        (true, Some(realm), Some(nonce)) => {
                            self.key = Some(message::long_term_key(
                                &self.username,
                                &realm,
                                &self.password,
                            ));
                            self.realm = Some(realm);
                            self.nonce = Some(nonce);
                            continue;
                        }
                        _ => return Err(Error::Response(code, reason)),
                    }
                }
                _ => return Err(Error::State("turn: unexpected response class".to_string())),
            }
        }
        Err(Error::Unauthorized)
    }
}

fn channel_data(channel: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + data.len() + 3);
    out.extend_from_slice(&channel.to_be_bytes());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// Parse a ChannelData frame (top two bits `01`) into its channel and payload.
pub(crate) fn parse_channel_data(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    if raw.len() < 4 || raw[0] & 0xc0 != 0x40 {
        return None;
    }
    let channel = u16::from_be_bytes([raw[0], raw[1]]);
    let length = u16::from_be_bytes([raw[2], raw[3]]) as usize;
    let end = 4usize.checked_add(length)?;
    if end > raw.len() {
        return None;
    }
    Some((channel, raw[4..end].to_vec()))
}
