//! Hostname resolution: libc `getaddrinfo`, cached, off the reactor.
//!
//! Literal IPs and `localhost` never touch the resolver. Every other name is
//! looked up on a blocking worker thread — `getaddrinfo` blocks — and cached
//! with [`TTL`]. Addresses keep `getaddrinfo` order (the system's RFC 6724
//! preference); duplicates are dropped.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rt_net_common::sys;

/// How long a resolved name stays cached before it is looked up again.
pub const TTL: Duration = Duration::from_secs(60);

struct Entry {
    ips: Vec<IpAddr>,
    expires: Instant,
}

/// Resolve `host` to socket addresses on `port`, off the reactor.
pub async fn resolve(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let ips = resolve_ips(host).await?;
    Ok(ips
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect())
}

async fn resolve_ips(host: &str) -> io::Result<Vec<IpAddr>> {
    if let Some(ips) = literal_host(host) {
        return Ok(ips);
    }
    if let Some(ips) = cached(host) {
        return Ok(ips);
    }
    let ips = lookup(host).await?;
    store(host, &ips);
    Ok(ips)
}

async fn lookup(host: &str) -> io::Result<Vec<IpAddr>> {
    if let Some(ips) = injected(host) {
        return Ok(ips);
    }
    let name = host.to_owned();
    tokio::task::spawn_blocking(move || sys::resolve_host(&name))
        .await
        .map_err(worker_failed)?
}

fn literal_host(host: &str) -> Option<Vec<IpAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(vec![ip]);
    }
    host.eq_ignore_ascii_case("localhost").then(loopback)
}

fn loopback() -> Vec<IpAddr> {
    vec![
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ]
}

fn cached(host: &str) -> Option<Vec<IpAddr>> {
    let map = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = map.get(host)?;
    (entry.expires > Instant::now()).then(|| entry.ips.clone())
}

fn store(host: &str, ips: &[IpAddr]) {
    let entry = Entry {
        ips: ips.to_vec(),
        expires: Instant::now() + TTL,
    };
    let mut map = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.insert(host.to_owned(), entry);
}

fn cache() -> &'static Mutex<HashMap<String, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn worker_failed(error: tokio::task::JoinError) -> io::Error {
    io::Error::other(format!("rt-net dns: lookup worker failed: {error}"))
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn inject(host: &str, ips: Vec<IpAddr>) {
    let mut map = injected_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.insert(host.to_owned(), ips);
}

#[cfg(any(test, feature = "test-hooks"))]
fn injected(host: &str) -> Option<Vec<IpAddr>> {
    let map = injected_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.get(host).cloned()
}

#[cfg(any(test, feature = "test-hooks"))]
fn injected_map() -> &'static Mutex<HashMap<String, Vec<IpAddr>>> {
    static INJECTED: OnceLock<Mutex<HashMap<String, Vec<IpAddr>>>> = OnceLock::new();
    INJECTED.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(not(any(test, feature = "test-hooks")))]
fn injected(_host: &str) -> Option<Vec<IpAddr>> {
    None
}
