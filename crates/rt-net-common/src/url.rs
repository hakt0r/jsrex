//! A minimal absolute-URL parser: enough for `fetch` to reach an HTTP origin.
//!
//! Only `http`/`https` schemes are understood. Scheme is preserved so HTTPS can
//! slot in behind a TLS stage; `fetch` rejects it for now rather than
//! downgrading.

use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// A parsed absolute URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// Lowercased scheme, e.g. `http`.
    pub scheme: String,
    /// Host (name or literal), e.g. `127.0.0.1`.
    pub host: String,
    /// Effective port (scheme default when omitted).
    pub port: u16,
    /// Path, always starting with `/`.
    pub path: String,
    /// Query string without the leading `?`, if present.
    pub query: Option<String>,
}

impl Url {
    /// Parse an absolute URL like `http://host:port/path?query`.
    pub fn parse(input: &str) -> Result<Url, UrlError> {
        let (scheme, rest) = input.split_once("://").ok_or(UrlError::BadUrl)?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(UrlError::UnsupportedScheme(scheme));
        }

        // Authority ends at the first `/`, `?` or `#`.
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..end];
        let remainder = &rest[end..];
        if authority.is_empty() {
            return Err(UrlError::MissingHost);
        }

        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !h.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (
                h.to_string(),
                p.parse::<u16>().map_err(|_| UrlError::BadPort)?,
            ),
            _ => (authority.to_string(), default_port(&scheme)),
        };
        if host.is_empty() {
            return Err(UrlError::MissingHost);
        }

        // Strip any fragment; split path from query.
        let no_fragment = remainder.split('#').next().unwrap_or(remainder);
        let (path, query) = match no_fragment.split_once('?') {
            Some((p, q)) => (p.to_string(), Some(q.to_string())),
            None => (no_fragment.to_string(), None),
        };
        let path = if path.is_empty() {
            "/".to_string()
        } else {
            path
        };

        Ok(Url {
            scheme,
            host,
            port,
            path,
            query,
        })
    }

    /// The request-target: path plus `?query` when present.
    pub fn request_target(&self) -> String {
        match &self.query {
            Some(q) => format!("{}?{}", self.path, q),
            None => self.path.clone(),
        }
    }

    /// The value for the `Host` header (omits the port when it is the scheme
    /// default).
    pub fn host_header(&self) -> String {
        if self.port == default_port(&self.scheme) {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// The host as a single socket address, synchronously.
    ///
    /// Only `localhost` and IP literals are handled here; full name resolution
    /// is asynchronous and off the reactor (see the crate's `dns` module).
    pub fn socket_addr(&self) -> io::Result<SocketAddr> {
        if self.host.eq_ignore_ascii_case("localhost") {
            return Ok(SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)));
        }
        match self.host.parse::<IpAddr>() {
            Ok(ip) => Ok(SocketAddr::new(ip, self.port)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "rt-net: host {:?} needs the asynchronous resolver, not a sync address",
                    self.host
                ),
            )),
        }
    }
}

fn default_port(scheme: &str) -> u16 {
    match scheme {
        "https" => 443,
        _ => 80,
    }
}

/// Why a URL could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    /// No `scheme://` prefix.
    BadUrl,
    /// A scheme other than `http`/`https`.
    UnsupportedScheme(String),
    /// No host between the scheme and the path.
    MissingHost,
    /// A port that is not a valid `u16`.
    BadPort,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UrlError::BadUrl => f.write_str("not an absolute URL"),
            UrlError::UnsupportedScheme(s) => write!(f, "unsupported scheme {s:?}"),
            UrlError::MissingHost => f.write_str("missing host"),
            UrlError::BadPort => f.write_str("bad port"),
        }
    }
}

impl std::error::Error for UrlError {}
