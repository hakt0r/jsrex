//! Cross-process TLS session tickets.
//!
//! A per-process ticket key makes resumption miss whenever a client lands on a
//! different worker process. `config.json` `tls.ticketKey` (64 hex chars = 32
//! bytes) gives every process the same AES-256-GCM key, so a reused session is
//! accepted by any of them. Without it the provider's random rotator is used.

use std::fmt;

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::server::ProducesTickets;

const LIFETIME: u32 = 12 * 60 * 60;

pub fn from_config() -> Option<std::sync::Arc<dyn ProducesTickets>> {
    let value = rt_paths::string(&["tls", "ticketKey"])?;
    let key = decode_hex(&value)?;
    Some(std::sync::Arc::new(SharedTickets::new(key)?))
}

fn decode_hex(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 {
        return None;
    }
    let mut key = [0u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(key)
}

struct SharedTickets {
    key: LessSafeKey,
    rng: SystemRandom,
}

impl SharedTickets {
    fn new(key: [u8; 32]) -> Option<Self> {
        let key = UnboundKey::new(&AES_256_GCM, &key).ok()?;
        Some(Self {
            key: LessSafeKey::new(key),
            rng: SystemRandom::new(),
        })
    }
}

impl fmt::Debug for SharedTickets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedTickets").finish_non_exhaustive()
    }
}

impl ProducesTickets for SharedTickets {
    fn enabled(&self) -> bool {
        true
    }

    fn lifetime(&self) -> u32 {
        LIFETIME
    }

    fn encrypt(&self, plain: &[u8]) -> Option<Vec<u8>> {
        let mut nonce_bytes = [0u8; NONCE_LEN];
        self.rng.fill(&mut nonce_bytes).ok()?;
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut body = plain.to_vec();
        self.key
            .seal_in_place_append_tag(nonce, Aad::empty(), &mut body)
            .ok()?;
        let mut wire = Vec::with_capacity(NONCE_LEN + body.len());
        wire.extend_from_slice(&nonce_bytes);
        wire.extend_from_slice(&body);
        Some(wire)
    }

    fn decrypt(&self, cipher: &[u8]) -> Option<Vec<u8>> {
        let (nonce_bytes, body) = cipher.split_first_chunk::<NONCE_LEN>()?;
        let nonce = Nonce::assume_unique_for_key(*nonce_bytes);
        let mut body = body.to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::empty(), &mut body)
            .ok()?;
        Some(plain.to_vec())
    }
}
