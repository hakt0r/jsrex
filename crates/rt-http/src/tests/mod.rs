//! Track K tests: op names, a real HTTPS round-trip through the ring (server and
//! client), and proof the decrypted request body is an arena `BufRef` (zero-copy).

use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::client;
use crate::server::{self, ResponseDescriptor, ServeConfig};
use crate::{ClientConfig, StagedRequest};

mod alpn;
mod arena_growth;
mod h2c;
mod hello_retry;
mod http2_client;
mod http2_limits;
mod ktls;
mod mtls;
mod reload;
mod roundtrip;
mod session;
mod sni;
mod ws;

/// Budget for a server thread to finish its exchange. It bounds a broken test
/// rather than a loaded machine: the loop ends as soon as the work is done.
const SERVE_BUDGET: Duration = Duration::from_secs(300);
/// Ring poll granularity; `wait` returns immediately when something is ready.
const DRIVE_TICK: Duration = Duration::from_millis(1);

#[derive(Debug)]
struct RequestMeta {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

#[derive(Debug)]
struct CapturedRequest {
    request: StagedRequest,
    meta: RequestMeta,
}

/// Read a staged request's method/target/headers the way the runtime does: from
/// the raw head in the plaintext arena, falling back to materialized fields.
fn request_meta(reactor: &Reactor, req: &StagedRequest) -> RequestMeta {
    let Some(head) = req.raw_head else {
        return RequestMeta {
            method: req.method.clone(),
            target: req.url.clone(),
            headers: req.headers.clone(),
        };
    };
    let arena = reactor.arena(head.arena);
    let bytes = &arena[head.offset as usize..(head.offset + head.len) as usize];
    let parsed = rt_net::parse_request_head(bytes)
        .expect("parse raw head")
        .expect("raw head is complete");
    RequestMeta {
        method: parsed.method,
        target: parsed.target,
        headers: parsed.headers,
    }
}

/// Run a future on a current-thread Tokio runtime with IO + time (the reactor's
/// `AsyncFd` and the client paths need it).
fn run<F: Future>(f: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime");
    rt.block_on(f)
}

/// A self-signed certificate for `localhost` (PEM chain + PEM key). The client
/// trusts it via `client_config_with_ca_pem`.
fn test_identity() -> (String, String) {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
        .expect("generate self-signed cert");
    (certified.cert.pem(), certified.signing_key.serialize_pem())
}

/// A self-signed identity valid for exactly `name`.
fn identity_for(name: &str) -> (String, String) {
    let c = rcgen::generate_simple_self_signed(vec![name.to_string()]).expect("generate cert");
    (c.cert.pem(), c.signing_key.serialize_pem())
}

/// The DER of the first certificate in a PEM.
fn cert_der(pem: &str) -> Vec<u8> {
    let mut rdr = pem.as_bytes();
    let mut certs: Vec<_> = rustls_pemfile::certs(&mut rdr)
        .collect::<Result<Vec<_>, _>>()
        .expect("pem certs");
    certs.remove(0).as_ref().to_vec()
}

/// A root store trusting every certificate in `pems`.
fn trust_roots(pems: &[&str]) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    for pem in pems {
        for cert in rustls_pemfile::certs(&mut pem.as_bytes()) {
            roots.add(cert.expect("cert")).expect("add root");
        }
    }
    roots
}

/// A client config trusting every certificate in `pems`.
fn trust_store(pems: &[&str]) -> ClientConfig {
    crate::client_config_from_root_store(trust_roots(pems))
}

/// Drive a server until `stop` is set (probe connections send no requests).
fn serve_probe(
    config: ServeConfig,
    stop: Arc<AtomicBool>,
) -> (SocketAddr, std::thread::JoinHandle<()>) {
    let (addr_tx, addr_rx) = mpsc::channel::<SocketAddr>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            addr_tx.send(server.local_addr().expect("addr")).unwrap();
            let mut completions = Vec::new();
            let deadline = Instant::now() + SERVE_BUDGET;
            while !stop.load(Ordering::SeqCst) && Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                let drained = server.dispatch();
                if !drained.requests.is_empty() {
                    let descriptors: Vec<ResponseDescriptor> = drained
                        .requests
                        .iter()
                        .map(|_| ResponseDescriptor {
                            status: 200,
                            headers: Vec::new(),
                            body: b"ok".to_vec(),
                            sse: false,
                            sse_cell: None,
                        })
                        .collect();
                    server.respond(descriptors.into_iter().map(Some).collect());
                }
                reactor.wait(DRIVE_TICK).await.expect("wait");
            }
        })
    });
    (addr_rx.recv().expect("addr"), handle)
}

/// A client config trusting every certificate in `pems`, advertising `alpn`.
fn alpn_client_config(pems: &[&str], alpn: &[&[u8]]) -> ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    for pem in pems {
        for cert in rustls_pemfile::certs(&mut pem.as_bytes()) {
            roots.add(cert.expect("cert")).expect("add root");
        }
    }
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Arc::new(config)
}

/// A server thread driven by [`serve_thread`]. Joining it is the readiness
/// signal: the client has already read every response, so the thread may stop.
struct ServeThread {
    done: Arc<AtomicBool>,
    handle: std::thread::JoinHandle<()>,
}

impl ServeThread {
    fn join(self) -> std::thread::Result<()> {
        self.done.store(true, Ordering::SeqCst);
        self.handle.join()
    }
}

/// Drive a server on its own thread until it has answered `want` requests and
/// drained the connection, collecting the staged requests for assertions.
fn serve_thread(
    cert_pem: String,
    key_pem: String,
    want: usize,
) -> (
    u16,
    mpsc::Receiver<Vec<CapturedRequest>>,
    ServeThread,
) {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let (req_tx, req_rx) = mpsc::channel::<Vec<CapturedRequest>>();
    let done = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&done);
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).tls(cert_pem.into_bytes(), key_pem.into_bytes());
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            let port = server.local_addr().expect("local addr").port();
            port_tx.send(port).unwrap();

            let mut completions = Vec::new();
            let mut handled = 0usize;
            let mut collected: Vec<CapturedRequest> = Vec::new();
            let mut staged: Vec<(StagedRequest, RequestMeta, Vec<u8>, Option<u32>)> = Vec::new();
            let deadline = Instant::now() + SERVE_BUDGET;
            let mut delivered = false;
            while !stop.load(Ordering::SeqCst) && Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                for req in server.dispatch().requests {
                    let stream = req.body_stream;
                    let meta = request_meta(&reactor, &req);
                    staged.push((req, meta, Vec::new(), stream));
                }
                let mut all_drained = !staged.is_empty();
                for (_, _, body, stream) in &mut staged {
                    let Some(id) = *stream else { continue };
                    let pulled = server.request_pull(id);
                    body.extend(pulled.chunks.into_iter().flatten());
                    if pulled.done || pulled.cancelled {
                        *stream = None;
                    } else {
                        all_drained = false;
                    }
                }
                if all_drained {
                    let descriptors: Vec<ResponseDescriptor> = staged
                        .iter()
                        .map(|(_, meta, _, _)| ResponseDescriptor {
                            status: 200,
                            headers: vec![("content-type".to_string(), "text/plain".to_string())],
                            body: format!("hello {}", meta.target).into_bytes(),
                            sse: false,
                            sse_cell: None,
                        })
                        .collect();
                    for (mut req, meta, body, _) in staged.drain(..) {
                        if req.body_stream.is_some() {
                            req.body = crate::server::BodySource::Owned(body);
                            req.body_stream = None;
                        }
                        collected.push(CapturedRequest { request: req, meta });
                    }
                    handled += descriptors.len();
                    server.respond(descriptors.into_iter().map(Some).collect());
                }
                if !delivered && handled >= want {
                    let _ = req_tx.send(std::mem::take(&mut collected));
                    delivered = true;
                }
                reactor.wait(DRIVE_TICK).await.expect("wait");
            }
            if !delivered {
                let _ = req_tx.send(collected);
            }
        })
    });
    (
        port_rx.recv().expect("port"),
        req_rx,
        ServeThread { done, handle },
    )
}

/// Dial `addr` but present `name` in SNI; return the peer certificate chain.
fn probe(addr: SocketAddr, config: ClientConfig, name: &str) -> Result<Vec<Vec<u8>>, String> {
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let server_name =
            rustls::pki_types::ServerName::try_from(name.to_string()).map_err(|e| e.to_string())?;
        client::probe_peer_certificates(&reactor, addr, config, server_name)
            .await
            .map_err(|e| e.to_string())
    })
}

/// A verifier that accepts any certificate, so a probe can observe which cert a
/// server presents for *any* SNI name (the name would otherwise have to match the
/// cert for the handshake to complete). Test-only.
#[derive(Debug)]
struct AcceptAnyCert;

impl rustls::client::danger::ServerCertVerifier for AcceptAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::aws_lc_rs::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// A client config that accepts any certificate (test-only).
fn insecure_client_config() -> ClientConfig {
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("versions")
    .dangerous()
    .with_custom_certificate_verifier(Arc::new(AcceptAnyCert))
    .with_no_client_auth();
    Arc::new(config)
}

/// Dial `addr`, present `name` in SNI, and return the presented cert chain —
/// regardless of whether the name matches the cert (the verifier accepts all).
fn probe_cert(addr: SocketAddr, name: &str) -> Result<Vec<Vec<u8>>, String> {
    let name = name.to_string();
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let server_name =
            rustls::pki_types::ServerName::try_from(name).map_err(|e| e.to_string())?;
        client::probe_peer_certificates(&reactor, addr, insecure_client_config(), server_name)
            .await
            .map_err(|e| e.to_string())
    })
}
