use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::attr;
use crate::message::{self, Message};
use crate::turn::server::TurnServerConfig;

const NONCE_LIFETIME: Duration = Duration::from_secs(600);

pub(crate) struct Denied {
    pub(crate) challenge: Option<(String, String)>,
}

/// Validate long-term credentials on `request`. An empty user table allows the
/// transaction (loopback/dev); otherwise USERNAME, REALM, NONCE and
/// MESSAGE-INTEGRITY must all be present and correct.
pub(crate) fn authorize(
    config: &TurnServerConfig,
    nonces: &mut HashMap<String, Instant>,
    raw: &[u8],
    request: &Message,
) -> Result<Option<Vec<u8>>, Denied> {
    if config.users.is_empty() {
        return Ok(None);
    }
    let username = request.text(attr::USERNAME).map(str::to_owned);
    let nonce = request.text(attr::NONCE).map(str::to_owned);
    let (Some(username), Some(nonce)) = (username, nonce) else {
        return Err(challenge(config, nonces));
    };
    let valid = nonces
        .get(&nonce)
        .is_some_and(|expiry| *expiry > Instant::now());
    if request.text(attr::REALM) != Some(config.realm.as_str()) || !valid {
        return Err(challenge(config, nonces));
    }
    let Some(user) = config.users.iter().find(|c| c.username == username) else {
        return Err(Denied { challenge: None });
    };
    let key = message::long_term_key(&username, &config.realm, &user.password);
    if message::verify_integrity(raw, &key).is_err() {
        return Err(Denied { challenge: None });
    }
    Ok(Some(key))
}

fn challenge(config: &TurnServerConfig, nonces: &mut HashMap<String, Instant>) -> Denied {
    let nonce = random_hex().unwrap_or_default();
    if nonce.is_empty() {
        return Denied { challenge: None };
    }
    nonces.insert(nonce.clone(), Instant::now() + NONCE_LIFETIME);
    Denied {
        challenge: Some((config.realm.clone(), nonce)),
    }
}

pub(crate) fn requested_lifetime(config: &TurnServerConfig, request: &Message) -> Duration {
    match request.get(attr::LIFETIME) {
        Some(attr::Attribute::Lifetime(seconds)) => Duration::from_secs(*seconds as u64),
        _ => config.lifetime,
    }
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
