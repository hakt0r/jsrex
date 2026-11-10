use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::server::{self, ResponseDescriptor, ServeConfig};
use crate::CertIdentity;

use super::{cert_der, identity_for, probe_cert, run};

enum ReloadCmd {
    Identities(Vec<CertIdentity>, mpsc::Sender<Result<(), String>>),
    Refile(mpsc::Sender<Result<(), String>>),
    Stop,
}

/// Drive a server in its own thread, accepting reload commands between ticks.
fn reload_server(
    config: ServeConfig,
) -> (
    SocketAddr,
    mpsc::Sender<ReloadCmd>,
    std::thread::JoinHandle<()>,
) {
    let (addr_tx, addr_rx) = mpsc::channel::<SocketAddr>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<ReloadCmd>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            addr_tx.send(server.local_addr().expect("addr")).unwrap();
            let mut completions = Vec::new();
            loop {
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
                let mut stop = false;
                while let Ok(cmd) = cmd_rx.try_recv() {
                    match cmd {
                        ReloadCmd::Identities(ids, tx) => {
                            let _ =
                                tx.send(server.reload_identities(&ids).map_err(|e| e.to_string()));
                        }
                        ReloadCmd::Refile(tx) => {
                            let _ = tx.send(server.reload().map_err(|e| e.to_string()));
                        }
                        ReloadCmd::Stop => stop = true,
                    }
                }
                if stop {
                    return;
                }
                reactor.wait(Duration::from_millis(5)).await.expect("wait");
            }
        })
    });
    (addr_rx.recv().expect("addr"), cmd_tx, handle)
}

#[test]
fn hot_reload_swaps_certificates_without_rebind() {
    let (ca, ka) = identity_for("reload.test");
    let (cb, kb) = identity_for("reload.test"); // same name, different cert
    let der_a = cert_der(&ca);
    let der_b = cert_der(&cb);
    assert_ne!(der_a, der_b, "the two test certs must differ");

    let config = ServeConfig::on_port(0).tls_identities(vec![CertIdentity::new(
        ["reload.test"],
        ca.clone(),
        ka.clone(),
    )]);
    let (addr, cmd, handle) = reload_server(config);

    // 1. serve cert A.
    assert_eq!(probe_cert(addr, "reload.test").unwrap()[0], der_a);

    // 2. a reload from a broken PEM surfaces an error and keeps serving A.
    let (tx, rx) = mpsc::channel();
    cmd.send(ReloadCmd::Identities(
        vec![CertIdentity::new(
            ["reload.test"],
            b"not a pem".to_vec(),
            kb.clone(),
        )],
        tx,
    ))
    .unwrap();
    assert!(rx.recv().unwrap().is_err(), "bad PEM must error");
    assert_eq!(
        probe_cert(addr, "reload.test").unwrap()[0],
        der_a,
        "still A"
    );

    // 3. swap to cert B via reload; the listener is unchanged.
    let (tx, rx) = mpsc::channel();
    cmd.send(ReloadCmd::Identities(
        vec![CertIdentity::new(["reload.test"], cb.clone(), kb.clone())],
        tx,
    ))
    .unwrap();
    assert_eq!(rx.recv().unwrap(), Ok(()));

    // 4. a *new* connection gets B.
    assert_eq!(probe_cert(addr, "reload.test").unwrap()[0], der_b);

    cmd.send(ReloadCmd::Stop).unwrap();
    handle.join().unwrap();
}

/// Installing a brand-new SNI identity at runtime binds a host that was not
/// configured at bind time; the next handshake presents it while the listener
/// keeps its address and the default identity stays separate.
#[test]
fn runtime_identity_install_binds_a_new_host() {
    let (ca, ka) = identity_for("first.test");
    let (cb, kb) = identity_for("new.test");
    let (cdef, kdef) = identity_for("fallback.test");
    let der_a = cert_der(&ca);
    let der_b = cert_der(&cb);
    let der_def = cert_der(&cdef);

    let config = ServeConfig::on_port(0)
        .tls_identities(vec![CertIdentity::new(
            ["first.test"],
            ca.clone(),
            ka.clone(),
        )])
        .tls_default(cdef, kdef);
    let (addr, cmd, handle) = reload_server(config);

    assert_eq!(probe_cert(addr, "first.test").unwrap()[0], der_a);
    assert_eq!(
        probe_cert(addr, "new.test").unwrap()[0],
        der_def,
        "an unbound host falls back to the default"
    );

    let (tx, rx) = mpsc::channel();
    cmd.send(ReloadCmd::Identities(
        vec![
            CertIdentity::new(["first.test"], ca, ka),
            CertIdentity::new(["new.test"], cb, kb),
        ],
        tx,
    ))
    .unwrap();
    assert_eq!(rx.recv().unwrap(), Ok(()));

    assert_eq!(probe_cert(addr, "first.test").unwrap()[0], der_a);
    assert_eq!(
        probe_cert(addr, "new.test").unwrap()[0],
        der_b,
        "the pushed host is served with no rebind"
    );

    cmd.send(ReloadCmd::Stop).unwrap();
    handle.join().unwrap();
}

/// A blocking TLS client over a plain `TcpStream`, used to hold a connection open
/// across a reload.
struct RawClient {
    conn: rustls::ClientConnection,
    sock: TcpStream,
}

impl RawClient {
    fn connect(addr: SocketAddr, name: &str) -> std::io::Result<Self> {
        let conn = rustls::ClientConnection::new(
            super::insecure_client_config(),
            rustls::pki_types::ServerName::try_from(name.to_string()).unwrap(),
        )
        .map_err(|e| std::io::Error::other(e.to_string()))?;
        let sock = TcpStream::connect(addr)?;
        sock.set_read_timeout(Some(Duration::from_millis(200)))?;
        let mut client = Self { conn, sock };
        client.conn.complete_io(&mut client.sock)?;
        Ok(client)
    }

    fn peer(&self) -> Vec<u8> {
        self.conn.peer_certificates().expect("peer certs")[0]
            .as_ref()
            .to_vec()
    }

    /// Send `req` and read one response (headers + `Content-Length` body).
    fn exchange(&mut self, req: &[u8]) -> Vec<u8> {
        self.conn.writer().write_all(req).expect("write request");
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        for _ in 0..200 {
            let _ = self.conn.complete_io(&mut self.sock);
            while let Ok(n) = self.conn.reader().read(&mut buf) {
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
            if let Some(pos) = out.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&out[..pos]).to_lowercase();
                let cl = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if out.len() >= pos + 4 + cl {
                    return out;
                }
            }
        }
        out
    }
}

/// A connection that is already open when a reload happens keeps serving; only
/// new connections see the new certificate.
#[test]
fn open_connection_survives_reload() {
    let (ca, ka) = identity_for("open.test");
    let (cb, kb) = identity_for("open.test");
    let der_a = cert_der(&ca);
    let der_b = cert_der(&cb);

    let config = ServeConfig::on_port(0).tls_identities(vec![CertIdentity::new(
        ["open.test"],
        ca.clone(),
        ka.clone(),
    )]);
    let (addr, cmd, handle) = reload_server(config);

    let mut client = RawClient::connect(addr, "open.test").expect("connect");
    assert_eq!(client.peer(), der_a);
    let r1 = client.exchange(b"GET /a HTTP/1.1\r\nHost: open.test\r\n\r\n");
    assert!(
        String::from_utf8_lossy(&r1).contains("200"),
        "pre-reload response: {:?}",
        String::from_utf8_lossy(&r1)
    );

    // Reload to cert B.
    let (tx, rx) = mpsc::channel();
    cmd.send(ReloadCmd::Identities(
        vec![CertIdentity::new(["open.test"], cb.clone(), kb.clone())],
        tx,
    ))
    .unwrap();
    assert_eq!(rx.recv().unwrap(), Ok(()));

    // A new connection gets B ...
    assert_eq!(probe_cert(addr, "open.test").unwrap()[0], der_b);

    // ... while the already-open connection keeps working (still cert A).
    let r2 = client.exchange(b"GET /b HTTP/1.1\r\nHost: open.test\r\n\r\n");
    assert!(
        String::from_utf8_lossy(&r2).contains("200"),
        "post-reload response: {:?}",
        String::from_utf8_lossy(&r2)
    );

    cmd.send(ReloadCmd::Stop).unwrap();
    handle.join().unwrap();
}

fn temp_path(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("jsrex-http-{}-{tag}-{nanos}", std::process::id()))
}

/// File-backed identities: `reload()` re-reads the cert/key files; a bad file
/// leaves the last good set serving.
#[test]
fn reload_rereads_files() {
    let (ca, ka) = identity_for("file.test");
    let (cb, kb) = identity_for("file.test");
    let der_a = cert_der(&ca);
    let der_b = cert_der(&cb);

    let cert_path = temp_path("cert.pem");
    let key_path = temp_path("key.pem");
    std::fs::write(&cert_path, &ca).unwrap();
    std::fs::write(&key_path, &ka).unwrap();

    let identity =
        CertIdentity::from_files(["file.test"], &cert_path, &key_path).expect("from_files");
    let config = ServeConfig::on_port(0).tls_identities(vec![identity]);
    let (addr, cmd, handle) = reload_server(config);

    assert_eq!(probe_cert(addr, "file.test").unwrap()[0], der_a);

    // Overwrite the files with cert B and reload.
    std::fs::write(&cert_path, &cb).unwrap();
    std::fs::write(&key_path, &kb).unwrap();
    let (tx, rx) = mpsc::channel();
    cmd.send(ReloadCmd::Refile(tx)).unwrap();
    assert_eq!(rx.recv().unwrap(), Ok(()));
    assert_eq!(probe_cert(addr, "file.test").unwrap()[0], der_b);

    // Corrupt the cert file: reload errors, the old set keeps serving.
    std::fs::write(&cert_path, b"garbage, not PEM").unwrap();
    let (tx, rx) = mpsc::channel();
    cmd.send(ReloadCmd::Refile(tx)).unwrap();
    assert!(rx.recv().unwrap().is_err(), "bad file must error");
    assert_eq!(probe_cert(addr, "file.test").unwrap()[0], der_b, "still B");

    let _ = std::fs::remove_file(&cert_path);
    let _ = std::fs::remove_file(&key_path);
    cmd.send(ReloadCmd::Stop).unwrap();
    handle.join().unwrap();
}
