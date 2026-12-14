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

mod turnserver;
