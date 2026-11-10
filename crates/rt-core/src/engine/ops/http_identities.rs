use std::io;

use deno_core::op2;
use deno_core::OpState;

use super::super::RuntimeState;
use super::http::unknown_http_server;

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpIdentitySpec {
    names: Vec<String>,
    #[serde(default)]
    cert: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(rename = "certPath", default)]
    cert_path: Option<String>,
    #[serde(rename = "keyPath", default)]
    key_path: Option<String>,
}

impl HttpIdentitySpec {
    pub(crate) fn build(self) -> io::Result<rt_http::CertIdentity> {
        match (self.cert, self.key, self.cert_path, self.key_path) {
            (Some(cert), Some(key), _, _) => Ok(rt_http::CertIdentity::new(
                self.names,
                cert.into_bytes(),
                key.into_bytes(),
            )),
            (_, _, Some(cert), Some(key)) => {
                rt_http::CertIdentity::from_files(self.names, cert, key)
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:http: a tls identity needs cert+key or certPath+keyPath",
            )),
        }
    }
}

/// `op_http_set_identities` — atomically replace a live server's SNI identities.
///
/// The listener and existing connections are unaffected; the next handshake sees
/// the new set. The default identity (presented when SNI is absent) is unchanged.
/// On a bad PEM, a certificate that does not cover a configured name, or an
/// unknown server, the current set keeps serving and the error is returned.
#[op2]
pub(crate) fn op_http_set_identities(
    state: &mut OpState,
    server: u32,
    #[serde] identities: Vec<HttpIdentitySpec>,
) -> Result<(), io::Error> {
    let ids = build_all(identities)?;
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.http_servers.get_mut(&server) {
        Some(server) => server.reload_identities(&ids),
        None => Err(unknown_http_server(server)),
    }
}

pub(crate) fn build_all(specs: Vec<HttpIdentitySpec>) -> io::Result<Vec<rt_http::CertIdentity>> {
    specs.into_iter().map(HttpIdentitySpec::build).collect()
}
