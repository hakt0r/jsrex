use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert, ResolvesServerCertUsingSni};
use rustls::sign::CertifiedKey;

use super::provider;

/// Where an identity's PEM came from, so it can be re-read on
/// `Server::reload`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentitySource {
    /// PEM held in memory (reload reuses it).
    Inline,
    /// PEM read from these files; reload re-reads them.
    Files { cert: PathBuf, key: PathBuf },
}

/// A certificate identity: a PEM chain + private key, presented when the
/// client's SNI name matches one of `names`.
///
/// Names may be exact (`www.example.com`) or wildcard (`*.example.com`); see
/// [`CertResolver`] for the matching rules. On registration the leaf certificate
/// is validated to actually cover each name (a wildcard name requires the cert
/// to carry the wildcard SAN), so a misconfiguration fails loudly rather than
/// presenting a wrong certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertIdentity {
    pub names: Vec<String>,
    pub cert_pem: Vec<u8>,
    pub key_pem: Vec<u8>,
    pub source: IdentitySource,
}

impl CertIdentity {
    /// An in-memory identity (a chain + key valid for `names`).
    pub fn new(
        names: impl IntoIterator<Item = impl Into<String>>,
        cert_pem: impl Into<Vec<u8>>,
        key_pem: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            names: names.into_iter().map(Into::into).collect(),
            cert_pem: cert_pem.into(),
            key_pem: key_pem.into(),
            source: IdentitySource::Inline,
        }
    }

    /// A file-backed identity: the PEM is read now and re-read on reload.
    pub fn from_files(
        names: impl IntoIterator<Item = impl Into<String>>,
        cert_path: impl Into<PathBuf>,
        key_path: impl Into<PathBuf>,
    ) -> io::Result<Self> {
        let cert = cert_path.into();
        let key = key_path.into();
        Ok(Self {
            names: names.into_iter().map(Into::into).collect(),
            cert_pem: std::fs::read(&cert)?,
            key_pem: std::fs::read(&key)?,
            source: IdentitySource::Files { cert, key },
        })
    }

    /// Re-read the PEM from disk when this identity is file-backed.
    pub fn reread(&self) -> io::Result<Self> {
        match &self.source {
            IdentitySource::Inline => Ok(self.clone()),
            IdentitySource::Files { cert, key } => Ok(Self {
                names: self.names.clone(),
                cert_pem: std::fs::read(cert)?,
                key_pem: std::fs::read(key)?,
                source: self.source.clone(),
            }),
        }
    }

    /// The file paths this identity reads from, if any.
    pub fn file_paths(&self) -> Option<(&Path, &Path)> {
        match &self.source {
            IdentitySource::Inline => None,
            IdentitySource::Files { cert, key } => Some((cert.as_path(), key.as_path())),
        }
    }

    /// Build the rustls `CertifiedKey` for this identity.
    fn certified_key(&self, provider: &rustls::crypto::CryptoProvider) -> io::Result<CertifiedKey> {
        let certs = load_certs(&self.cert_pem)?;
        let key = load_key(&self.key_pem)?;
        CertifiedKey::from_der(certs, key, provider).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt-http: identity: {e}"),
            )
        })
    }
}

fn load_certs(cert_pem: &[u8]) -> io::Result<Vec<CertificateDer<'static>>> {
    let certs = rustls_pemfile::certs(&mut &cert_pem[..])
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("rt-http: cert PEM: {e}"),
            )
        })?;
    if certs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "rt-http: no certificates in cert PEM",
        ));
    }
    Ok(certs)
}

fn load_key(key_pem: &[u8]) -> io::Result<PrivateKeyDer<'static>> {
    rustls_pemfile::private_key(&mut &key_pem[..])
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("rt-http: key PEM: {e}")))?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "rt-http: no key in key PEM"))
}

/// Validate that `ck`'s leaf certificate covers `name` (exact or wildcard).
///
/// rustls's own [`ResolvesServerCertUsingSni`] performs the check. A wildcard is
/// not representable as a `DnsName`, so it is probed with two concrete
/// single-label hosts under the wildcard: a cert carrying `*.example.com` covers
/// both, whereas a cert that does not carry the wildcard SAN covers neither.
fn validate_covers(ck: &CertifiedKey, name: &str) -> io::Result<()> {
    let mut probe = ResolvesServerCertUsingSni::new();
    let err = |e: rustls::Error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt-http: SNI {name:?}: {e}"),
        )
    };
    match name.strip_prefix("*.") {
        Some(rest) => {
            probe
                .add(&format!("jsrex-wildcard-probe-a.{rest}"), ck.clone())
                .map_err(err)?;
            probe
                .add(&format!("jsrex-wildcard-probe-b.{rest}"), ck.clone())
                .map_err(err)?;
        }
        None => probe.add(name, ck.clone()).map_err(err)?,
    }
    Ok(())
}

/// The live certificate set a [`CertResolver`] selects from.
#[derive(Debug, Default)]
struct CertSet {
    /// Exact (lowercased) name -> key.
    exact: HashMap<String, Arc<CertifiedKey>>,
    /// Wildcard suffix (lowercased, e.g. `.example.com`) -> key.
    wildcard: HashMap<String, Arc<CertifiedKey>>,
    /// Presented when nothing matches or no SNI is sent.
    default: Option<Arc<CertifiedKey>>,
}

impl CertSet {
    fn build(
        identities: &[CertIdentity],
        default: Option<&CertIdentity>,
        provider: &rustls::crypto::CryptoProvider,
    ) -> io::Result<Self> {
        let mut exact = HashMap::new();
        let mut wildcard = HashMap::new();
        for id in identities {
            if id.names.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "rt-http: an SNI identity has no names",
                ));
            }
            let ck = Arc::new(id.certified_key(provider)?);
            for name in &id.names {
                let lower = name.to_ascii_lowercase();
                validate_covers(&ck, &lower)?;
                match lower.strip_prefix("*.") {
                    Some(rest) => {
                        wildcard.insert(format!(".{rest}"), Arc::clone(&ck));
                    }
                    None => {
                        exact.insert(lower, Arc::clone(&ck));
                    }
                }
            }
        }
        let default = match default {
            Some(d) => Some(Arc::new(d.certified_key(provider)?)),
            None => match identities.first() {
                Some(first) => Some(Arc::new(first.certified_key(provider)?)),
                None => None,
            },
        };
        if default.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt-http: no TLS identity configured",
            ));
        }
        Ok(Self {
            exact,
            wildcard,
            default,
        })
    }

    /// RFC 6125-style lookup: **exact beats wildcard**; a wildcard matches
    /// exactly one label and never the apex; among wildcards the longest (most
    /// specific) suffix wins; no match falls back to the default.
    fn lookup(&self, name: &str) -> Arc<CertifiedKey> {
        let name = name.to_ascii_lowercase();
        if let Some(ck) = self.exact.get(&name) {
            return Arc::clone(ck);
        }
        let mut best: Option<(&String, &Arc<CertifiedKey>)> = None;
        for (suffix, ck) in &self.wildcard {
            if let Some(prefix) = name.strip_suffix(suffix.as_str()) {
                if !prefix.is_empty() && !prefix.contains('.') {
                    if best.map_or(true, |(s, _)| suffix.len() > s.len()) {
                        best = Some((suffix, ck));
                    }
                }
            }
        }
        match best {
            Some((_, ck)) => Arc::clone(ck),
            None => self.default.clone().expect("CertSet always has a default"),
        }
    }
}

/// A **reloadable** SNI certificate resolver.
///
/// The live [`CertSet`] sits behind `RwLock<Arc<CertSet>>`. `resolve` takes a
/// brief read lock, clones the `Arc` and drops the lock, so the selection is made
/// **per handshake** against the current set. [`reload`](CertResolver::reload)
/// builds a new set and swaps it in atomically: the same `ServerConfig` (and thus
/// the same listener) keeps serving, existing connections are untouched, and only
/// *new* connections see the change.
pub struct CertResolver {
    state: RwLock<Arc<CertSet>>,
}

impl std::fmt::Debug for CertResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (exact, wildcard) = self
            .state
            .read()
            .map(|s| (s.exact.len(), s.wildcard.len()))
            .unwrap_or((0, 0));
        f.debug_struct("CertResolver")
            .field("exact", &exact)
            .field("wildcard", &wildcard)
            .finish()
    }
}

impl CertResolver {
    /// Build a resolver from `identities` (SNI-selected) and a `default`.
    pub fn new(identities: &[CertIdentity], default: Option<&CertIdentity>) -> io::Result<Self> {
        let set = CertSet::build(identities, default, &provider())?;
        Ok(Self {
            state: RwLock::new(Arc::new(set)),
        })
    }

    /// Atomically replace the live set. On any error (bad PEM, a certificate that
    /// does not cover a configured name) the old set keeps serving and the error
    /// is returned.
    pub fn reload(
        &self,
        identities: &[CertIdentity],
        default: Option<&CertIdentity>,
    ) -> io::Result<()> {
        let set = CertSet::build(identities, default, &provider())?;
        *self.state.write().expect("cert resolver poisoned") = Arc::new(set);
        Ok(())
    }

    fn snapshot(&self) -> Arc<CertSet> {
        Arc::clone(&self.state.read().expect("cert resolver poisoned"))
    }
}

impl ResolvesServerCert for CertResolver {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let set = self.snapshot();
        Some(match client_hello.server_name() {
            Some(name) => set.lookup(name),
            None => set.default.clone().expect("CertSet always has a default"),
        })
    }
}
