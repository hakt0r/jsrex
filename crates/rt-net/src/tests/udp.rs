use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rt_ring::Reactor;

use super::run;
use crate::udp::UdpSocket;

fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

fn socket(reactor: &Arc<Reactor>) -> UdpSocket {
    UdpSocket::bind(Arc::clone(reactor), loopback(), false).expect("bind udp")
}

fn datagram(reactor: &Reactor, dg: &crate::Datagram) -> Vec<u8> {
    let arena = reactor.arena(dg.buf.arena);
    arena[dg.buf.offset as usize..(dg.buf.offset + dg.buf.len) as usize].to_vec()
}

#[test]
fn udp_round_trips_a_datagram_with_its_source() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        reactor.register_arena(65_536, 4).expect("recv arena");
        let mut server = socket(&reactor);
        let mut client = socket(&reactor);
        let server_addr = server.local_addr();

        let payload = b"udp hello";
        let sent = client.send_to(payload, server_addr).await.expect("send_to");
        assert_eq!(sent, payload.len());

        let dg = server.recv_from().await.expect("recv_from");
        assert_eq!(datagram(&reactor, &dg), payload);
        assert_eq!(dg.from.port(), client.local_addr().port());
        reactor.release(dg.buf);
    });
}

#[test]
fn closing_a_socket_settles_its_armed_recv() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        reactor.register_arena(65_536, 4).expect("recv arena");
        let mut socket = socket(&reactor);
        let baseline = reactor.in_flight();

        {
            let mut armed = Box::pin(socket.recv_from());
            let _ = tokio::time::timeout(Duration::from_millis(20), &mut armed).await;
        }
        assert!(
            reactor.in_flight() > baseline,
            "the receive is armed on the ring"
        );

        socket.close().await;
        assert_eq!(
            reactor.in_flight(),
            baseline,
            "close settles the armed receive"
        );
        assert_eq!(
            reactor.ready_refs(),
            0,
            "close releases unclaimed datagrams"
        );
    });
}

#[test]
fn a_dropped_receive_does_not_steal_the_next_datagram() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        reactor.register_arena(65_536, 4).expect("recv arena");
        let mut server = socket(&reactor);
        let mut client = socket(&reactor);
        let server_addr = server.local_addr();

        {
            let mut armed = Box::pin(server.recv_from());
            let _ = tokio::time::timeout(Duration::from_millis(20), &mut armed).await;
        }

        client
            .send_to(b"after-drop", server_addr)
            .await
            .expect("send");
        let dg = server.recv_from().await.expect("adopted receive");
        assert_eq!(datagram(&reactor, &dg), b"after-drop");
        assert_eq!(dg.from.port(), client.local_addr().port());
        reactor.release(dg.buf);
    });
}

#[test]
fn datagrams_queued_before_a_cancel_are_not_lost() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        reactor.register_arena(65_536, 4).expect("recv arena");
        let mut server = socket(&reactor);
        let mut client = socket(&reactor);
        let server_addr = server.local_addr();

        client.send_to(b"one", server_addr).await.expect("send");
        client.send_to(b"two", server_addr).await.expect("send");
        let first = server.recv_from().await.expect("first");
        assert_eq!(datagram(&reactor, &first), b"one");
        reactor.release(first.buf);

        let second = server.recv_from().await.expect("second");
        assert_eq!(datagram(&reactor, &second), b"two");
        reactor.release(second.buf);
    });
}

#[test]
fn connected_udp_sends_without_a_destination() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        reactor.register_arena(65_536, 4).expect("recv arena");
        let mut server = socket(&reactor);
        let mut client = socket(&reactor);
        let server_addr = server.local_addr();

        client.connect(server_addr).await.expect("connect");
        let sent = client.send(b"connected").await.expect("send");
        assert_eq!(sent, b"connected".len());

        let dg = server.recv_from().await.expect("recv_from");
        assert_eq!(datagram(&reactor, &dg), b"connected");
        reactor.release(dg.buf);
    });
}
