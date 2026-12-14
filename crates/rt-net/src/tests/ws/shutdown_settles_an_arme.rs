use super::*;

/// A client whose receive is dropped mid-flight leaves one op armed; shutdown
/// cancels and reaps it before the descriptor goes away.
#[test]
pub(crate) fn shutdown_settles_an_armed_receive() {
    run_ws_server(|addr, done| {
        client_runtime().block_on(async move {
            let reactor = Arc::new(Reactor::new(1024).expect("client reactor"));
            let url = format!("ws://127.0.0.1:{}/", addr.port());
            let mut client = WsClient::connect(&reactor, &url).await.expect("connect");
            let baseline = reactor.in_flight();

            {
                let mut armed = Box::pin(client.recv());
                let _ = tokio::time::timeout(Duration::from_millis(50), &mut armed).await;
            }
            assert!(
                reactor.in_flight() > baseline,
                "the receive is armed on the ring"
            );

            client.shutdown().await;
            assert_eq!(
                reactor.in_flight(),
                baseline,
                "shutdown settles the armed receive"
            );
            assert_eq!(
                reactor.ready_refs(),
                0,
                "shutdown releases unclaimed frames"
            );
            done.store(true, Ordering::SeqCst);
        });
    });
}
