use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::UdpSocket;
use rt_ring::Reactor;

use crate::attr::{self, Attribute};
use crate::client::datagram_bytes;
use crate::error::Error;
use crate::message::{self, Class, Message};

const NONCE_LIFETIME: Duration = Duration::from_secs(600);

/// One username/password pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub username: String,
    pub password: String,
}

/// Server authentication policy.
#[derive(Clone, Debug)]
pub enum Auth {
    /// No authentication (open binding server).
    None,
    /// Short-term credentials (RFC 8489 §9.1.1): USERNAME + MESSAGE-INTEGRITY.
    ShortTerm(Vec<Credential>),
    /// Long-term credentials (RFC 8489 §9.2): REALM + NONCE + MD5 key.
    LongTerm {
        realm: String,
        users: Vec<Credential>,
    },
}

/// Binding server configuration.
#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub software: Option<String>,
    pub auth: Auth,
    pub response_origin: Option<SocketAddr>,
    pub other_address: Option<SocketAddr>,
    pub fingerprint: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            software: Some("jsrex".to_string()),
            auth: Auth::None,
            response_origin: None,
            other_address: None,
            fingerprint: true,
        }
    }
}

/// A stateless-ish binding server: the only state is issued nonces for
/// long-term credentials.
pub struct BindingServer {
    config: ServerConfig,
    nonces: HashMap<String, Instant>,
}

struct Authorized {
    key: Option<Vec<u8>>,
    challenge: Option<(String, String)>,
}

impl BindingServer {
    pub fn new(config: ServerConfig) -> Self {
        Self {
            config,
            nonces: HashMap::new(),
        }
    }

    pub fn config(&self) -> &ServerConfig {
        &self.config
    }

    /// Handle one datagram. Returns the response bytes, or `None` for anything
    /// that is not a binding request (indications are silently dropped).
    pub fn handle(
        &mut self,
        raw: &[u8],
        from: SocketAddr,
        source: SocketAddr,
        now: Instant,
    ) -> Option<Vec<u8>> {
        let request = Message::decode(raw).ok()?;
        if request.method != message::method::BINDING || request.class != Class::Request {
            return None;
        }
        self.nonces.retain(|_, expiry| *expiry > now);
        match self.authorize(raw, &request, now) {
            Ok(auth) => Some(self.success(&request, from, source, &auth)),
            Err(auth) => Some(self.unauthorized(&request, &auth)),
        }
    }

    fn authorize(
        &mut self,
        raw: &[u8],
        request: &Message,
        now: Instant,
    ) -> Result<Authorized, Authorized> {
        match self.config.auth.clone() {
            Auth::None => Ok(Authorized {
                key: None,
                challenge: None,
            }),
            Auth::ShortTerm(users) => self.short_term(raw, request, &users),
            Auth::LongTerm { realm, users } => self.long_term(raw, request, &realm, &users, now),
        }
    }

    fn short_term(
        &self,
        raw: &[u8],
        request: &Message,
        users: &[Credential],
    ) -> Result<Authorized, Authorized> {
        let username = request.text(attr::USERNAME);
        let credential = username.and_then(|name| users.iter().find(|c| c.username == name));
        let credential = match credential {
            Some(credential) => credential,
            None => {
                return Err(Authorized {
                    key: None,
                    challenge: None,
                })
            }
        };
        let key = credential.password.as_bytes().to_vec();
        if message::verify_integrity(raw, &key).is_err() {
            return Err(Authorized {
                key: None,
                challenge: None,
            });
        }
        Ok(Authorized {
            key: Some(key),
            challenge: None,
        })
    }

    fn long_term(
        &mut self,
        raw: &[u8],
        request: &Message,
        realm: &str,
        users: &[Credential],
        now: Instant,
    ) -> Result<Authorized, Authorized> {
        let username = request.text(attr::USERNAME).map(str::to_owned);
        let request_realm = request.text(attr::REALM).map(str::to_owned);
        let nonce = request.text(attr::NONCE).map(str::to_owned);
        let Some(username) = username else {
            return Err(self.challenge(realm, now));
        };
        let Some(nonce) = nonce else {
            return Err(self.challenge(realm, now));
        };
        let user = users.iter().find(|c| c.username == username);
        let valid_nonce = self.nonces.get(&nonce).is_some_and(|expiry| *expiry > now);
        if request_realm.as_deref() != Some(realm) || !valid_nonce {
            return Err(self.challenge(realm, now));
        }
        let Some(user) = user else {
            return Err(Authorized {
                key: None,
                challenge: None,
            });
        };
        let key = message::long_term_key(&username, realm, &user.password);
        if message::verify_integrity(raw, &key).is_err() {
            return Err(Authorized {
                key: None,
                challenge: None,
            });
        }
        Ok(Authorized {
            key: Some(key),
            challenge: None,
        })
    }

    fn challenge(&mut self, realm: &str, now: Instant) -> Authorized {
        let nonce = match random_hex() {
            Some(nonce) => nonce,
            None => {
                return Authorized {
                    key: None,
                    challenge: None,
                }
            }
        };
        self.nonces.insert(nonce.clone(), now + NONCE_LIFETIME);
        Authorized {
            key: None,
            challenge: Some((realm.to_string(), nonce)),
        }
    }

    fn success(
        &self,
        request: &Message,
        from: SocketAddr,
        source: SocketAddr,
        auth: &Authorized,
    ) -> Vec<u8> {
        let mut response = Message::new(
            message::method::BINDING,
            Class::Success,
            request.transaction_id,
        );
        response.attributes.push(Attribute::XorMappedAddress(from));
        response.attributes.push(Attribute::MappedAddress(from));
        let origin = self.config.response_origin.unwrap_or(source);
        response.attributes.push(Attribute::ResponseOrigin(origin));
        if let Some(other) = self.config.other_address {
            response.attributes.push(Attribute::OtherAddress(other));
        }
        if let Some(software) = &self.config.software {
            response
                .attributes
                .push(Attribute::Software(software.clone()));
        }
        if let Some((realm, nonce)) = &auth.challenge {
            response.attributes.push(Attribute::Realm(realm.clone()));
            response.attributes.push(Attribute::Nonce(nonce.clone()));
        }
        let fingerprint = self.fingerprint(request);
        response
            .encode_with(auth.key.as_deref(), fingerprint)
            .unwrap_or_default()
    }

    fn unauthorized(&self, request: &Message, auth: &Authorized) -> Vec<u8> {
        let mut response = Message::new(
            message::method::BINDING,
            Class::Error,
            request.transaction_id,
        );
        response.attributes.push(Attribute::ErrorCode {
            code: 401,
            reason: "Unauthorized".to_string(),
        });
        if let Some((realm, nonce)) = &auth.challenge {
            response.attributes.push(Attribute::Realm(realm.clone()));
            response.attributes.push(Attribute::Nonce(nonce.clone()));
        }
        if let Some(software) = &self.config.software {
            response
                .attributes
                .push(Attribute::Software(software.clone()));
        }
        let fingerprint = self.fingerprint(request);
        response
            .encode_with(auth.key.as_deref(), fingerprint)
            .unwrap_or_default()
    }

    fn fingerprint(&self, request: &Message) -> bool {
        self.config.fingerprint || request.get(attr::FINGERPRINT).is_some()
    }
}

/// A binding server bound to a real `rt-net` UDP socket.
pub struct UdpBindingServer {
    reactor: Arc<Reactor>,
    socket: UdpSocket,
    inner: BindingServer,
}

impl UdpBindingServer {
    pub fn bind(
        reactor: Arc<Reactor>,
        addr: SocketAddr,
        config: ServerConfig,
    ) -> Result<Self, Error> {
        let socket = UdpSocket::bind(Arc::clone(&reactor), addr, true)?;
        Ok(Self {
            reactor,
            socket,
            inner: BindingServer::new(config),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.socket.local_addr()
    }

    pub fn cancel_token(&self) -> Arc<rt_net::CancelToken> {
        self.socket.cancel_token()
    }

    /// Receive one datagram, answer it when it is a binding request, and report
    /// what happened. A non-STUN datagram is ignored.
    pub async fn next(&mut self) -> Result<Served, Error> {
        let datagram = self.socket.recv_from().await?;
        let from = datagram.from;
        let raw = datagram_bytes(&self.reactor, &datagram).to_vec();
        self.reactor.release(datagram.buf);
        let local = self.socket.local_addr();
        let response = self.inner.handle(&raw, from, local, Instant::now());
        let answered = response.is_some();
        if let Some(bytes) = response {
            self.socket.send_to(&bytes, from).await?;
        }
        Ok(Served { from, answered })
    }
}

/// What one server tick did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Served {
    pub from: SocketAddr,
    pub answered: bool,
}

fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    let mut out = String::with_capacity(32);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    Some(out)
}
