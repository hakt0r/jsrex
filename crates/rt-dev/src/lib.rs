//! Development certificates: a local CA, leaf certificates and ACME CSRs.
//!
//! Nothing here touches the production certificate path. A dev CA lives in a
//! caller-chosen directory (the CLI defaults to the XDG state dir, never a
//! served root), and every leaf is signed by that CA. `jsrex serve` uses this
//! module; deployed nodes keep using operator-provisioned identities.

pub mod plugin;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};

const CA_CERT: &str = "rootCA.pem";
const CA_KEY: &str = "rootCA-key.pem";
const LEAF_CERT: &str = "cert.pem";
const LEAF_KEY: &str = "key.pem";
const LEAF_META: &str = "certificate.json";
const CSR_KEY: &str = "acme-key.pem";
const CA_NAME: &str = "jsrex development CA";
const LEAF_DAYS: u64 = 30;
const SECONDS_PER_DAY: u64 = 86_400;

/// A locally issued leaf certificate plus the CA a browser must trust.
pub struct Issued {
    pub cert: String,
    pub key: String,
    pub ca: String,
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
    pub ca_path: PathBuf,
    pub reissued: bool,
}

/// A fresh key and CSR for an ACME order.
pub struct Request {
    pub key: String,
    pub key_path: PathBuf,
    pub csr_der: Vec<u8>,
}

/// Issue (or reuse) a leaf for `names`, signed by the local CA in `dir`.
pub fn local_certificate(dir: &Path, names: &[String], force: bool) -> io::Result<Issued> {
    fs::create_dir_all(dir)?;
    let ca = local_ca(dir)?;
    let (cert_path, key_path) = (dir.join(LEAF_CERT), dir.join(LEAF_KEY));
    if !force && reusable(dir, names, &cert_path, &key_path) {
        return Ok(issued(dir, false));
    }
    let key = KeyPair::generate().map_err(rcgen_error)?;
    let issuer = Issuer::from_params(&ca.params, &ca.key);
    let cert = leaf_params(names)?
        .signed_by(&key, &issuer)
        .map_err(rcgen_error)?;
    write_private(&key_path, key.serialize_pem().as_bytes())?;
    fs::write(&cert_path, cert.pem())?;
    write_meta(dir, names)?;
    Ok(issued(dir, true))
}

/// Generate a key and CSR for an ACME HTTP-01 order covering `names`.
pub fn acme_request(dir: &Path, names: &[String]) -> io::Result<Request> {
    fs::create_dir_all(dir)?;
    let key = KeyPair::generate().map_err(rcgen_error)?;
    let csr = leaf_params(names)?
        .serialize_request(&key)
        .map_err(rcgen_error)?;
    let key_path = dir.join(CSR_KEY);
    write_private(&key_path, key.serialize_pem().as_bytes())?;
    Ok(Request {
        key: key.serialize_pem(),
        key_path,
        csr_der: csr.der().to_vec(),
    })
}

struct Ca {
    params: CertificateParams,
    key: KeyPair,
}

fn local_ca(dir: &Path) -> io::Result<Ca> {
    let (cert_path, key_path) = (dir.join(CA_CERT), dir.join(CA_KEY));
    if cert_path.is_file() {
        let pem = fs::read_to_string(&key_path).ok();
        if let Some(key) = pem.and_then(|pem| KeyPair::from_pem(&pem).ok()) {
            return Ok(Ca {
                params: ca_params()?,
                key,
            });
        }
    }
    let key = KeyPair::generate().map_err(rcgen_error)?;
    let params = ca_params()?;
    let cert = params.self_signed(&key).map_err(rcgen_error)?;
    write_private(&key_path, key.serialize_pem().as_bytes())?;
    fs::write(&cert_path, cert.pem())?;
    Ok(Ca { params, key })
}

fn ca_params() -> io::Result<CertificateParams> {
    let mut params = CertificateParams::new(Vec::new()).map_err(rcgen_error)?;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    params.distinguished_name = distinguished(CA_NAME);
    Ok(params)
}

fn leaf_params(names: &[String]) -> io::Result<CertificateParams> {
    let mut params = CertificateParams::new(names.to_vec()).map_err(rcgen_error)?;
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.distinguished_name =
        distinguished(names.first().map(String::as_str).unwrap_or("localhost"));
    Ok(params)
}

fn distinguished(name: &str) -> DistinguishedName {
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, name);
    dn
}

fn issued(dir: &Path, reissued: bool) -> Issued {
    Issued {
        cert: read(&dir.join(LEAF_CERT)),
        key: read(&dir.join(LEAF_KEY)),
        ca: read(&dir.join(CA_CERT)),
        cert_path: dir.join(LEAF_CERT),
        key_path: dir.join(LEAF_KEY),
        ca_path: dir.join(CA_CERT),
        reissued,
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn reusable(dir: &Path, names: &[String], cert: &Path, key: &Path) -> bool {
    if !cert.is_file() || !key.is_file() {
        return false;
    }
    let Some((saved, created)) = meta(dir) else {
        return false;
    };
    saved == names && fresh(created)
}

fn fresh(created: u64) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    now.saturating_sub(created) < LEAF_DAYS * SECONDS_PER_DAY
}

fn meta(dir: &Path) -> Option<(Vec<String>, u64)> {
    let text = fs::read_to_string(dir.join(LEAF_META)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let names = value
        .get("names")?
        .as_array()?
        .iter()
        .map(|name| name.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()?;
    Some((names, value.get("created")?.as_u64()?))
}

fn write_meta(dir: &Path, names: &[String]) -> io::Result<()> {
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let value = serde_json::json!({ "names": names, "created": created });
    fs::write(dir.join(LEAF_META), value.to_string())
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::write(path, bytes)?;
    private_mode(path)
}

#[cfg(unix)]
fn private_mode(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn private_mode(_path: &Path) -> io::Result<()> {
    Ok(())
}

fn rcgen_error(error: rcgen::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jsrex-dev-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn issues_a_leaf_signed_by_a_persistent_ca() {
        let dir = temp_dir("issue");
        let names = vec!["localhost".to_string(), "127.0.0.1".to_string()];
        let first = local_certificate(&dir, &names, false).expect("issue");
        assert!(first.reissued);
        assert!(first.ca.contains("BEGIN CERTIFICATE"));
        assert!(first.cert_path.is_file());

        let second = local_certificate(&dir, &names, false).expect("reuse");
        assert!(!second.reissued);
        assert_eq!(first.ca, second.ca);
    }

    #[test]
    fn new_names_reissue() {
        let dir = temp_dir("names");
        local_certificate(&dir, &["localhost".to_string()], false).expect("issue");
        let changed = local_certificate(&dir, &["dev.test".to_string()], false).expect("reissue");
        assert!(changed.reissued);
    }

    #[test]
    fn force_reissues_the_leaf() {
        let dir = temp_dir("force");
        let names = vec!["localhost".to_string()];
        local_certificate(&dir, &names, false).expect("issue");
        let forced = local_certificate(&dir, &names, true).expect("force");
        assert!(forced.reissued);
    }

    #[test]
    fn csr_has_a_key_and_der() {
        let dir = temp_dir("csr");
        let request = acme_request(&dir, &["example.test".to_string()]).expect("csr");
        assert!(request.key.contains("BEGIN PRIVATE KEY"));
        assert!(!request.csr_der.is_empty());
        assert!(request.key_path.is_file());
    }
}
