use std::io;
use std::sync::Arc;

/// Whether a TLS listener requires a client certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientAuthMode {
    /// A client certificate is mandatory.
    Required,
    /// A client may omit a certificate; one presented must chain to the CA.
    Optional,
}

impl ClientAuthMode {
    /// Parse the wire spelling: `required`, `require` (alias), or `optional`.
    pub fn parse(value: &str) -> io::Result<Self> {
        match value {
            "required" | "require" => Ok(Self::Required),
            "optional" => Ok(Self::Optional),
            other => Err(invalid(format!(
                "rt-http: clientAuth must be 'required' or 'optional', got {other:?}"
            ))),
        }
    }
}

/// A client-certificate trust bundle and the policy for presenting one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientAuth {
    ca_pem: Vec<u8>,
    mode: ClientAuthMode,
}

impl ClientAuth {
    /// Trust the PEM-encoded CA bundle `ca_pem` in `mode`.
    pub fn new(ca_pem: impl Into<Vec<u8>>, mode: ClientAuthMode) -> Self {
        Self {
            ca_pem: ca_pem.into(),
            mode,
        }
    }

    /// Resolve optional native arguments into a client-auth policy.
    ///
    /// A CA with no mode defaults to [`ClientAuthMode::Required`]; a mode with
    /// no CA, or both inline and file CA, is an `InvalidInput` error.
    pub fn resolve(
        mode: Option<&str>,
        ca: Option<Vec<u8>>,
        ca_path: Option<&str>,
    ) -> io::Result<Option<Self>> {
        let mode = mode.map(ClientAuthMode::parse).transpose()?;
        let ca = ca_bundle(ca, ca_path)?;
        match (mode, ca) {
            (None, None) => Ok(None),
            (None, Some(ca)) => Ok(Some(Self::new(ca, ClientAuthMode::Required))),
            (Some(mode), Some(ca)) => Ok(Some(Self::new(ca, mode))),
            (Some(_), None) => Err(invalid(
                "rt-http: clientAuth needs clientCa or clientCaPath".to_string(),
            )),
        }
    }

    /// The PEM-encoded CA bundle.
    pub fn ca_pem(&self) -> &[u8] {
        &self.ca_pem
    }

    /// The verification mode.
    pub fn mode(&self) -> ClientAuthMode {
        self.mode
    }

    pub fn verifier(
        &self,
    ) -> io::Result<Arc<dyn rustls::server::danger::ClientCertVerifier>> {
        let roots = Arc::new(super::roots_from_pem(&self.ca_pem)?);
        let builder =
            rustls::server::WebPkiClientVerifier::builder_with_provider(roots, super::provider());
        let built = match self.mode {
            ClientAuthMode::Required => builder.build(),
            ClientAuthMode::Optional => builder.allow_unauthenticated().build(),
        };
        built.map_err(|e| invalid(format!("rt-http: client auth: {e}")))
    }
}

fn ca_bundle(ca: Option<Vec<u8>>, ca_path: Option<&str>) -> io::Result<Option<Vec<u8>>> {
    match (ca, ca_path) {
        (Some(_), Some(_)) => Err(invalid(
            "rt-http: choose clientCa or clientCaPath, not both".to_string(),
        )),
        (Some(ca), None) => Ok(Some(ca)),
        (None, Some(path)) => Ok(Some(std::fs::read(path)?)),
        (None, None) => Ok(None),
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
