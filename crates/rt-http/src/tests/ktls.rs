use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::server::{self, ResponseDescriptor, ServeConfig};
use crate::StagedRequest;

use super::{alpn_client_config, request_meta, run, test_identity};

/// Drive a server, answer every request, and report how many connections moved
/// onto the kernel record layer once the client is done.
fn serve_ktls(
    cert_pem: String,
    key_pem: String,
    want: usize,
    hold: Duration,
    file: Option<std::path::PathBuf>,
    eager: bool,
) -> (u16, mpsc::Receiver<(u64, u64)>, std::thread::JoinHandle<()>) {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let (stats_tx, stats_rx) = mpsc::channel::<(u64, u64)>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).tls(cert_pem.into_bytes(), key_pem.into_bytes());
            let config = if eager { config.ktls(true) } else { config };
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            port_tx
                .send(server.local_addr().expect("local addr").port())
                .unwrap();

            let mut completions = Vec::new();
            let mut handled = 0usize;
            let mut settle: Option<Instant> = None;
            // Requests still waiting for their body, in the server's pending order.
            let mut waiting: Vec<(Option<u32>, String)> = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                let staged: Vec<StagedRequest> = server.dispatch().requests;
                for req in &staged {
                    waiting.push((req.body_stream, request_meta(&reactor, req).target));
                }
                if !waiting.is_empty() {
                    let mut descriptors = Vec::with_capacity(waiting.len());
                    let mut keep = Vec::new();
                    for (stream, target) in waiting.drain(..) {
                        // A streamed body must be read before answering, or the
                        // transport closes the connection under it.
                        let body_ready = match stream {
                            None => true,
                            Some(id) => {
                                let _ = server.request_all_state(id);
                                server.request_take(id).is_some()
                            }
                        };
                        if !body_ready {
                            keep.push((stream, target));
                            descriptors.push(ResponseDescriptor {
                                status: 0,
                                headers: Vec::new(),
                                body: Vec::new(),
                                sse: false,
                                sse_cell: None,
                            });
                            continue;
                        }
                        descriptors.push(ResponseDescriptor {
                            status: 200,
                            headers: vec![("content-type".to_string(), "text/plain".to_string())],
                            body: match file {
                                Some(_) => Vec::new(),
                                None => format!("hello {target}").into_bytes(),
                            },
                            sse: false,
                            sse_cell: None,
                        });
                    }
                    waiting = keep;
                    handled += descriptors.iter().filter(|d| d.status != 0).count();
                    let files = descriptors.iter().map(|_| file.clone()).collect();
                    server.respond_files(descriptors.into_iter().map(Some).collect(), files);
                    if handled >= want {
                        settle = Some(Instant::now() + hold);
                    }
                }
                if settle.is_some_and(|at| Instant::now() >= at) {
                    stats_tx
                        .send((
                            server.kernel_tls_switches(),
                            server.kernel_tls_rx_switches(),
                        ))
                        .unwrap();
                    return;
                }
                reactor.wait(Duration::from_millis(5)).await.expect("wait");
            }
            stats_tx
                .send((
                    server.kernel_tls_switches(),
                    server.kernel_tls_rx_switches(),
                ))
                .unwrap();
        })
    });
    (port_rx.recv().expect("port"), stats_rx, handle)
}

async fn read_until(
    tls: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    marker: &str,
) -> Vec<u8> {
    let mut seen = Vec::new();
    let mut buf = [0u8; 1024];
    while !String::from_utf8_lossy(&seen).contains(marker) {
        let n = tls.read(&mut buf).await.expect("TLS read");
        assert!(n > 0, "connection closed before {marker:?}");
        seen.extend_from_slice(&buf[..n]);
    }
    seen
}

#[test]
fn keep_alive_requests_continue_over_kernel_tls() {
    if !crate::tls::ktls::available() {
        eprintln!("skipping: this host has no kernel TLS support");
        return;
    }
    let (cert_pem, key_pem) = test_identity();
    let (port, stats_rx, handle) = serve_ktls(
        cert_pem.clone(),
        key_pem,
        2,
        Duration::from_millis(250),
        None,
        true,
    );

    let received = run(async move {
        let mut seen = 0usize;
        let config = alpn_client_config(&[&cert_pem], &[b"http/1.1"]);
        let tcp = tokio::net::TcpStream::connect(("localhost", port))
            .await
            .expect("connect");
        let connector = tokio_rustls::TlsConnector::from(config);
        let name = rustls::pki_types::ServerName::try_from("localhost").expect("name");
        let mut tls = connector.connect(name, tcp).await.expect("TLS connect");

        for path in ["/one", "/two"] {
            let request = format!("GET {path} HTTP/1.1\r\nhost: localhost\r\n\r\n");
            tls.write_all(request.as_bytes())
                .await
                .expect("write request");
            read_until(&mut tls, &format!("hello {path}")).await;
            seen += 1;
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        seen
    });

    assert_eq!(received, 2);
    let (switches, _) = stats_rx.recv().expect("stats");
    assert!(switches >= 1, "connection never moved to kernel TLS");
    handle.join().unwrap();
}

#[test]
fn large_post_switches_to_one_shot_receive() {
    if !crate::tls::ktls::available() {
        eprintln!("skipping: this host has no kernel TLS support");
        return;
    }
    let body = vec![b'x'; 64 * 1024];
    let body_len = body.len();
    let (cert_pem, key_pem) = test_identity();
    let (port, stats_rx, handle) = serve_ktls(
        cert_pem.clone(),
        key_pem,
        2,
        Duration::from_millis(250),
        None,
        true,
    );

    let answered = run(async move {
        let config = alpn_client_config(&[&cert_pem], &[b"http/1.1"]);
        let tcp = tokio::net::TcpStream::connect(("localhost", port))
            .await
            .expect("connect");
        let connector = tokio_rustls::TlsConnector::from(config);
        let name = rustls::pki_types::ServerName::try_from("localhost").expect("name");
        let mut tls = connector.connect(name, tcp).await.expect("TLS connect");

        // The first request keeps the connection busy until the record layer
        // moves into the kernel; the second one then triggers the receive-mode
        // switch on its content length.
        tls.write_all(b"GET /warm HTTP/1.1\r\nhost: localhost\r\n\r\n")
            .await
            .expect("warm request");
        read_until(&mut tls, "hello /warm").await;
        tokio::time::sleep(Duration::from_millis(100)).await;

        let head =
            format!("POST /big HTTP/1.1\r\nhost: localhost\r\ncontent-length: {body_len}\r\n\r\n");
        tls.write_all(head.as_bytes()).await.expect("head");
        tls.write_all(&body).await.expect("body");
        read_until(&mut tls, "hello /big").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        2
    });

    assert_eq!(answered, 2);
    let (switches, rx_switches) = stats_rx.recv().expect("stats");
    assert!(switches >= 1, "connection never moved to kernel TLS");
    assert!(
        rx_switches >= 1,
        "a {}-byte body should have switched receive mode",
        body_len
    );
    handle.join().unwrap();
}

#[test]
fn file_body_is_mapped_and_sent_over_ktls() {
    if !crate::tls::ktls::available() {
        eprintln!("skipping: this host has no kernel TLS support");
        return;
    }
    let path = std::env::temp_dir().join(format!("jsrex-ktls-file-{}", std::process::id()));
    let mut data = b"FILEBODY-".to_vec();
    data.extend(std::iter::repeat(b'x').take(256 * 1024));
    std::fs::write(&path, &data).expect("seed file");

    let (cert_pem, key_pem) = test_identity();
    let (port, stats_rx, handle) = serve_ktls(
        cert_pem.clone(),
        key_pem,
        1,
        Duration::from_millis(250),
        Some(path.clone()),
        true,
    );
    let want = data.len();

    let got = run(async move {
        let config = alpn_client_config(&[&cert_pem], &[b"http/1.1"]);
        let tcp = tokio::net::TcpStream::connect(("localhost", port))
            .await
            .expect("connect");
        let connector = tokio_rustls::TlsConnector::from(config);
        let name = rustls::pki_types::ServerName::try_from("localhost").expect("name");
        let mut tls = connector.connect(name, tcp).await.expect("TLS connect");
        tls.write_all(b"GET /file HTTP/1.1\r\nhost: localhost\r\n\r\n")
            .await
            .expect("request");

        let mut buf = Vec::new();
        let mut tmp = [0u8; 16 * 1024];
        loop {
            let n = tls.read(&mut tmp).await.expect("TLS read");
            assert!(n > 0, "connection closed before the body");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                if buf.len() >= head_end + 4 + want {
                    buf.drain(..head_end + 4);
                    break;
                }
            }
        }
        buf
    });

    assert_eq!(got.len(), want, "body length");
    assert_eq!(&got[..9], b"FILEBODY-", "body start");
    assert!(got[9..].iter().all(|b| *b == b'x'), "body contents");
    let (switches, _) = stats_rx.recv().expect("stats");
    assert!(switches >= 1, "connection never moved to kernel TLS");
    handle.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn adaptive_mode_installs_kernel_tls_after_a_large_response() {
    if !crate::tls::ktls_available() {
        eprintln!("skipping: this host has no kernel TLS support");
        return;
    }
    let want = 256 * 1024;
    let path = std::env::temp_dir().join(format!("jsrex-ktls-adaptive-{}", std::process::id()));
    std::fs::write(&path, vec![b'y'; want]).expect("seed file");

    let (cert_pem, key_pem) = test_identity();
    let (port, stats_rx, handle) = serve_ktls(
        cert_pem.clone(),
        key_pem,
        2,
        Duration::from_millis(300),
        Some(path.clone()),
        false,
    );

    let got = run(async move {
        let config = alpn_client_config(&[&cert_pem], &[b"http/1.1"]);
        let tcp = tokio::net::TcpStream::connect(("localhost", port))
            .await
            .expect("connect");
        let connector = tokio_rustls::TlsConnector::from(config);
        let name = rustls::pki_types::ServerName::try_from("localhost").expect("name");
        let mut tls = connector.connect(name, tcp).await.expect("TLS connect");
        let mut sizes = Vec::new();
        for _ in 0..2 {
            tls.write_all(b"GET /file HTTP/1.1\r\nhost: localhost\r\n\r\n")
                .await
                .expect("request");
            sizes.push(read_body_len(&mut tls, want).await);
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        sizes
    });

    assert_eq!(got, vec![want, want], "both files served whole");
    let (switches, _) = stats_rx.recv().expect("stats");
    assert!(
        switches >= 1,
        "a large response never moved the connection to kernel TLS"
    );
    handle.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

async fn read_body_len(
    tls: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    want: usize,
) -> usize {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 16 * 1024];
    loop {
        let n = tls.read(&mut tmp).await.expect("TLS read");
        assert!(n > 0, "connection closed before the body");
        buf.extend_from_slice(&tmp[..n]);
        if let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            if buf.len() >= head_end + 4 + want {
                return buf.len() - head_end - 4;
            }
        }
    }
}
