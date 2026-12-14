use super::*;

#[tokio::test]
pub(crate) async fn untrusted_certificate_is_rejected() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();

    let mut signals = Signals::new();
    let bind = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let config = ServeConfig::on_addr(bind).tls(cert_pem.into_bytes(), key_pem.into_bytes());
    let mut server = serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
    let addr = server.local_addr();

    let mut client = Client::connect(
        Arc::clone(&reactor),
        addr,
        "localhost",
        request(),
        ClientOptions::default(),
    )
    .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    let result = loop {
        assert!(
            Instant::now() < deadline,
            "a self-signed cert must be rejected, not hang"
        );
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        for req in server.dispatch() {
            server.respond(vec![echo(&req)]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            break result;
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    };

    assert!(
        result.is_err(),
        "an untrusted self-signed cert must be rejected"
    );
}


#[tokio::test]
pub(crate) async fn idle_request_overruns_its_deadline() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").expect("silent socket");
    let remote = silent.local_addr().expect("silent addr");

    let options = ClientOptions {
        timeout: Duration::from_millis(50),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(
        Arc::clone(&reactor),
        remote,
        "localhost",
        request(),
        options,
    )
    .expect("connect");

    assert!(!client.timed_out(), "fresh request is within its budget");
    while !client.timed_out() {
        client.tick(&[]).expect("client tick");
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    }
    assert!(
        client.take_result().is_none(),
        "a silent server yields no result"
    );
}
