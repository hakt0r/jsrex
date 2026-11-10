use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::UdpSocket;
use rt_ring::Reactor;
use tokio::sync::mpsc;

use crate::attr::{self, Attribute};
use crate::client::datagram_bytes;
use crate::error::Error;
use crate::message::{self, Class, Message};
use crate::server::Credential;
use crate::turn::auth::{requested_lifetime, Denied};
use crate::turn::client::parse_channel_data;
use crate::turn::relay::{permitted, relay_loop, RelayCommand};
use crate::turn::{
    CHANNEL_LIFETIME, DEFAULT_LIFETIME, FIRST_CHANNEL, LAST_CHANNEL, PERMISSION_LIFETIME,
    TRANSPORT_UDP,
};

/// TURN server configuration.
#[derive(Clone, Debug)]
pub struct TurnServerConfig {
    pub realm: String,
    pub users: Vec<Credential>,
    pub software: Option<String>,
    pub relay_ip: IpAddr,
    pub lifetime: Duration,
    pub fingerprint: bool,
}

impl TurnServerConfig {
    pub fn new(realm: impl Into<String>, relay_ip: IpAddr) -> Self {
        Self {
            realm: realm.into(),
            users: Vec::new(),
            software: Some("jsrex".to_string()),
            relay_ip,
            lifetime: Duration::from_secs(DEFAULT_LIFETIME as u64),
            fingerprint: true,
        }
    }
}

struct Allocation {
    key: Vec<u8>,
    expires: Instant,
    permissions: HashMap<IpAddr, Instant>,
    channels: HashMap<u16, (SocketAddr, Instant)>,
    commands: mpsc::Sender<RelayCommand>,
}

/// A UDP TURN server. Allocations live on `config.relay_ip` ephemeral ports;
/// each allocation has one relay task fed by commands from this loop.
pub struct TurnServer {
    reactor: Arc<Reactor>,
    socket: UdpSocket,
    config: Arc<TurnServerConfig>,
    allocations: HashMap<SocketAddr, Allocation>,
    nonces: HashMap<String, Instant>,
    peer_tx: mpsc::Sender<(SocketAddr, Vec<u8>)>,
    peer_rx: mpsc::Receiver<(SocketAddr, Vec<u8>)>,
}

impl TurnServer {
    pub fn bind(
        reactor: Arc<Reactor>,
        addr: SocketAddr,
        config: TurnServerConfig,
    ) -> Result<Self, Error> {
        let socket = UdpSocket::bind(Arc::clone(&reactor), addr, true)?;
        let (peer_tx, peer_rx) = mpsc::channel(256);
        Ok(Self {
            reactor,
            socket,
            config: Arc::new(config),
            allocations: HashMap::new(),
            nonces: HashMap::new(),
            peer_tx,
            peer_rx,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.socket.local_addr()
    }

    pub fn cancel_token(&self) -> Arc<rt_net::CancelToken> {
        self.socket.cancel_token()
    }

    /// Drive the server until its socket is cancelled or fails.
    pub async fn run(&mut self) -> Result<(), Error> {
        enum Event {
            Client(Result<rt_net::Datagram, std::io::Error>),
            Peer(Option<(SocketAddr, Vec<u8>)>),
            Expire,
        }
        loop {
            let event = {
                let socket = &mut self.socket;
                let peer_rx = &mut self.peer_rx;
                tokio::select! {
                    received = socket.recv_from() => Event::Client(received),
                    relayed = peer_rx.recv() => Event::Peer(relayed),
                    _ = tokio::time::sleep(Duration::from_secs(1)) => Event::Expire,
                }
            };
            match event {
                Event::Client(received) => {
                    let Ok(datagram) = received else {
                        return Ok(());
                    };
                    let from = datagram.from;
                    let raw = datagram_bytes(&self.reactor, &datagram).to_vec();
                    self.reactor.release(datagram.buf);
                    self.handle(&raw, from).await;
                }
                Event::Peer(relayed) => {
                    let Some((to, bytes)) = relayed else {
                        return Ok(());
                    };
                    let _ = self.socket.send_to(&bytes, to).await;
                }
                Event::Expire => self.expire(),
            }
        }
    }

    async fn handle(&mut self, raw: &[u8], from: SocketAddr) {
        if let Some((channel, payload)) = parse_channel_data(raw) {
            self.relay_channel(from, channel, &payload);
            return;
        }
        let Ok(request) = Message::decode(raw) else {
            return;
        };
        match (request.method, request.class) {
            (message::method::ALLOCATE, Class::Request) => self.allocate(raw, &request, from).await,
            (message::method::REFRESH, Class::Request) => self.refresh(raw, &request, from).await,
            (message::method::CREATE_PERMISSION, Class::Request) => {
                self.permission(raw, &request, from).await
            }
            (message::method::CHANNEL_BIND, Class::Request) => {
                self.channel_bind(raw, &request, from).await
            }
            (message::method::SEND, Class::Indication) => self.relay_send(raw, &request, from),
            (_, Class::Request) => {
                let reply = self.error(&request, 400, "Bad Request", None);
                self.reply(reply, from).await;
            }
            _ => {}
        }
    }

    async fn allocate(&mut self, raw: &[u8], request: &Message, from: SocketAddr) {
        let key = match self.authorize(raw, request) {
            Ok(key) => key,
            Err(denied) => {
                let reply = self.error(request, 401, "Unauthorized", Some(denied));
                return self.reply(reply, from).await;
            }
        };
        if self.allocations.contains_key(&from) {
            let reply = self.error(request, 437, "Allocation Mismatch", None);
            return self.reply(reply, from).await;
        }
        let transport = match request.get(attr::REQUESTED_TRANSPORT) {
            Some(Attribute::RequestedTransport(value)) => *value,
            _ => 0,
        };
        if transport != TRANSPORT_UDP {
            let reply = self.error(request, 442, "Unsupported Transport Protocol", None);
            return self.reply(reply, from).await;
        }
        let relay_addr = SocketAddr::new(self.config.relay_ip, 0);
        let relay = match UdpSocket::bind(Arc::clone(&self.reactor), relay_addr, false) {
            Ok(relay) => relay,
            Err(_) => {
                let reply = self.error(request, 508, "Insufficient Capacity", None);
                return self.reply(reply, from).await;
            }
        };
        let relayed = relay.local_addr();
        let (commands, receiver) = mpsc::channel(64);
        let reactor = Arc::clone(&self.reactor);
        let peer_tx = self.peer_tx.clone();
        tokio::spawn(relay_loop(reactor, relay, receiver, peer_tx, from));
        let lifetime = self.requested_lifetime(request);
        self.allocations.insert(
            from,
            Allocation {
                key: key.clone().unwrap_or_default(),
                expires: Instant::now() + lifetime,
                permissions: HashMap::new(),
                channels: HashMap::new(),
                commands,
            },
        );
        let attrs = vec![
            Attribute::XorRelayedAddress(relayed),
            Attribute::XorMappedAddress(from),
            Attribute::Lifetime(lifetime.as_secs() as u32),
        ];
        let reply = self.success(request, attrs, key.as_deref());
        self.reply(reply, from).await;
    }

    async fn refresh(&mut self, raw: &[u8], request: &Message, from: SocketAddr) {
        let key = match self.authorize(raw, request) {
            Ok(key) => key,
            Err(denied) => {
                let reply = self.error(request, 401, "Unauthorized", Some(denied));
                return self.reply(reply, from).await;
            }
        };
        let seconds = self.requested_lifetime(request).as_secs() as u32;
        if seconds == 0 {
            self.allocations.remove(&from);
        } else if let Some(allocation) = self.allocations.get_mut(&from) {
            allocation.expires = Instant::now() + Duration::from_secs(seconds as u64);
        } else {
            let reply = self.error(request, 437, "Allocation Mismatch", None);
            return self.reply(reply, from).await;
        }
        let attrs = vec![Attribute::Lifetime(seconds)];
        let reply = self.success(request, attrs, key.as_deref());
        self.reply(reply, from).await;
    }

    async fn permission(&mut self, raw: &[u8], request: &Message, from: SocketAddr) {
        let key = match self.authorize(raw, request) {
            Ok(key) => key,
            Err(denied) => {
                let reply = self.error(request, 401, "Unauthorized", Some(denied));
                return self.reply(reply, from).await;
            }
        };
        if !self.allocations.contains_key(&from) {
            let reply = self.error(request, 437, "Allocation Mismatch", None);
            return self.reply(reply, from).await;
        }
        let expiry = Instant::now() + Duration::from_secs(PERMISSION_LIFETIME as u64);
        let mut peers = Vec::new();
        for attribute in &request.attributes {
            if let Attribute::XorPeerAddress(peer) = attribute {
                peers.push(*peer);
            }
        }
        if peers.is_empty() {
            let reply = self.error(request, 400, "Bad Request", None);
            return self.reply(reply, from).await;
        }
        if let Some(allocation) = self.allocations.get_mut(&from) {
            for peer in &peers {
                allocation.permissions.insert(peer.ip(), expiry);
                let _ = allocation
                    .commands
                    .try_send(RelayCommand::Permission(peer.ip()));
            }
        }
        let reply = self.success(request, Vec::new(), key.as_deref());
        self.reply(reply, from).await;
    }

    async fn channel_bind(&mut self, raw: &[u8], request: &Message, from: SocketAddr) {
        let key = match self.authorize(raw, request) {
            Ok(key) => key,
            Err(denied) => {
                let reply = self.error(request, 401, "Unauthorized", Some(denied));
                return self.reply(reply, from).await;
            }
        };
        let number = match request.get(attr::CHANNEL_NUMBER) {
            Some(Attribute::ChannelNumber(number)) => *number,
            _ => {
                let reply = self.error(request, 400, "Bad Request", None);
                return self.reply(reply, from).await;
            }
        };
        let peer = match request.address(attr::XOR_PEER_ADDRESS) {
            Some(peer) => peer,
            None => {
                let reply = self.error(request, 400, "Bad Request", None);
                return self.reply(reply, from).await;
            }
        };
        if !(FIRST_CHANNEL..=LAST_CHANNEL).contains(&number) {
            let reply = self.error(request, 400, "Bad Request", None);
            return self.reply(reply, from).await;
        }
        let Some(allocation) = self.allocations.get_mut(&from) else {
            let reply = self.error(request, 437, "Allocation Mismatch", None);
            return self.reply(reply, from).await;
        };
        let expiry = Instant::now() + Duration::from_secs(CHANNEL_LIFETIME as u64);
        allocation.channels.insert(number, (peer, expiry));
        allocation.permissions.insert(peer.ip(), expiry);
        let _ = allocation
            .commands
            .try_send(RelayCommand::Channel { number, peer });
        let reply = self.success(request, Vec::new(), key.as_deref());
        self.reply(reply, from).await;
    }

    fn relay_send(&mut self, raw: &[u8], request: &Message, from: SocketAddr) {
        let Some(allocation) = self.allocations.get(&from) else {
            return;
        };
        if !self.config.users.is_empty() && message::verify_integrity(raw, &allocation.key).is_err()
        {
            return;
        }
        let Some(peer) = request.address(attr::XOR_PEER_ADDRESS) else {
            return;
        };
        if !permitted(&allocation.permissions, peer.ip()) {
            return;
        }
        let data = match request.get(attr::DATA) {
            Some(Attribute::Data(data)) => data.clone(),
            _ => return,
        };
        let _ = allocation
            .commands
            .try_send(RelayCommand::Send { to: peer, data });
    }

    fn relay_channel(&mut self, from: SocketAddr, channel: u16, payload: &[u8]) {
        let Some(allocation) = self.allocations.get(&from) else {
            return;
        };
        let Some((peer, expiry)) = allocation.channels.get(&channel) else {
            return;
        };
        if *expiry <= Instant::now() || !permitted(&allocation.permissions, peer.ip()) {
            return;
        }
        let _ = allocation.commands.try_send(RelayCommand::Send {
            to: *peer,
            data: payload.to_vec(),
        });
    }

    fn authorize(&mut self, raw: &[u8], request: &Message) -> Result<Option<Vec<u8>>, Denied> {
        crate::turn::auth::authorize(&self.config, &mut self.nonces, raw, request)
    }

    fn requested_lifetime(&self, request: &Message) -> Duration {
        requested_lifetime(&self.config, request)
    }

    fn success(&self, request: &Message, attrs: Vec<Attribute>, key: Option<&[u8]>) -> Vec<u8> {
        let mut message = Message::new(request.method, Class::Success, request.transaction_id);
        message.attributes.extend(attrs);
        if let Some(software) = &self.config.software {
            message
                .attributes
                .push(Attribute::Software(software.clone()));
        }
        message
            .encode_with(key, self.config.fingerprint)
            .unwrap_or_default()
    }

    fn error(&self, request: &Message, code: u16, reason: &str, denied: Option<Denied>) -> Vec<u8> {
        let mut message = Message::new(request.method, Class::Error, request.transaction_id);
        message.attributes.push(Attribute::ErrorCode {
            code,
            reason: reason.to_string(),
        });
        if let Some((realm, nonce)) = denied.and_then(|d| d.challenge) {
            message.attributes.push(Attribute::Realm(realm));
            message.attributes.push(Attribute::Nonce(nonce));
        }
        if let Some(software) = &self.config.software {
            message
                .attributes
                .push(Attribute::Software(software.clone()));
        }
        message
            .encode_with(None, self.config.fingerprint)
            .unwrap_or_default()
    }

    async fn reply(&mut self, reply: Vec<u8>, from: SocketAddr) {
        if reply.is_empty() {
            return;
        }
        let _ = self.socket.send_to(&reply, from).await;
    }

    fn expire(&mut self) {
        let now = Instant::now();
        self.allocations
            .retain(|_, allocation| allocation.expires > now);
        for allocation in self.allocations.values_mut() {
            allocation.permissions.retain(|_, expiry| *expiry > now);
            allocation.channels.retain(|_, (_, expiry)| *expiry > now);
        }
        self.nonces.retain(|_, expiry| *expiry > now);
    }
}
