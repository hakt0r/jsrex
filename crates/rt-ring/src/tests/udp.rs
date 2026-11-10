use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::io::RawFd;

use super::support::{run, wait_all};
use crate::net::{local_addr, recvmsg_source, sockaddr_bytes, udp_bind};
use crate::{BufRef, FdRef, Op, Reactor, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN};

const RECV_SLOT: usize = 65_536 + RECVMSG_HEADER_LEN as usize + RECVMSG_NAME_LEN as usize;

fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

#[test]
fn udp_sendto_and_recvmsg_round_trip() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        r.ensure_udp_recv_arena(RECV_SLOT, 4)
            .expect("udp recv group");
        let server = udp_bind(loopback(), false).expect("server bind");
        let client = udp_bind(loopback(), false).expect("client bind");
        let server_addr = local_addr(server).expect("server addr");

        let recv = r
            .submit(Op::RecvMsg {
                fd: FdRef::raw(server),
            })
            .expect("recvmsg");

        let payload = b"ping datagram";
        let ext = r.register_external(payload.as_ptr(), payload.len());
        let send = r
            .submit(Op::SendTo {
                fd: FdRef::raw(client),
                buf: BufRef {
                    arena: ext,
                    offset: 0,
                    len: payload.len() as u32,
                },
                addr: sockaddr_bytes(server_addr),
            })
            .expect("sendto");

        let done = wait_all(&r, &[recv, send]).await;
        let sent = done.iter().find(|c| c.op == send).expect("send completion");
        assert_eq!(sent.result, payload.len() as i32);

        let refs = r.take_refs(recv);
        assert_eq!(refs.len(), 1, "one datagram => one ref");
        let buf = refs[0];
        let seen = &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize];
        assert_eq!(seen, payload);

        let from = recvmsg_source(r.arena(buf.arena), buf).expect("source address");
        assert_eq!(from.port(), local_addr(client).expect("client addr").port());

        r.release(buf);
        let _ = r.submit(Op::Cancel { target: recv });
        r.unregister_external(ext);
        close(server);
        close(client);
    });
}

#[test]
fn datagram_from_an_unbound_source_carries_its_address() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        r.ensure_udp_recv_arena(RECV_SLOT, 4)
            .expect("udp recv group");
        let server = udp_bind(loopback(), false).expect("server bind");
        let server_addr = local_addr(server).expect("server addr");
        let sender = raw_udp();
        assert!(local_addr(sender).expect("sender addr").port() == 0);

        let recv = r
            .submit(Op::RecvMsg {
                fd: FdRef::raw(server),
            })
            .expect("recvmsg");

        let payload = b"hello from nowhere";
        let sa = sockaddr_bytes(server_addr);
        let n = unsafe {
            libc::sendto(
                sender,
                payload.as_ptr().cast(),
                payload.len(),
                0,
                sa.as_ptr().cast(),
                sa.len() as libc::socklen_t,
            )
        };
        assert_eq!(n, payload.len() as isize);

        wait_all(&r, &[recv]).await;
        let refs = r.take_refs(recv);
        let buf = refs.into_iter().next().expect("one datagram");
        let from = recvmsg_source(r.arena(buf.arena), buf).expect("source address");
        assert_eq!(from.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_ne!(
            from.port(),
            0,
            "the kernel assigned an ephemeral source port"
        );

        r.release(buf);
        let _ = r.submit(Op::Cancel { target: recv });
        close(sender);
        close(server);
    });
}

/// A datagram far larger than the 8 KiB TCP recv slot must round-trip intact:
/// `RecvMsg` draws the dedicated group, not the shared TCP pool.
#[test]
fn a_datagram_larger_than_the_tcp_slot_round_trips_intact() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        r.ensure_udp_recv_arena(RECV_SLOT, 4)
            .expect("udp recv group");
        r.register_arena(8_192, 4).expect("tcp recv arena");
        let server = udp_bind(loopback(), false).expect("server bind");
        let client = udp_bind(loopback(), false).expect("client bind");
        let server_addr = local_addr(server).expect("server addr");

        let recv = r
            .submit(Op::RecvMsg {
                fd: FdRef::raw(server),
            })
            .expect("recvmsg");

        let payload: Vec<u8> = (0..32 * 1024).map(|i| (i % 251) as u8).collect();
        let ext = r.register_external(payload.as_ptr(), payload.len());
        let send = r
            .submit(Op::SendTo {
                fd: FdRef::raw(client),
                buf: BufRef {
                    arena: ext,
                    offset: 0,
                    len: payload.len() as u32,
                },
                addr: sockaddr_bytes(server_addr),
            })
            .expect("sendto");

        let done = wait_all(&r, &[recv, send]).await;
        let sent = done.iter().find(|c| c.op == send).expect("send completion");
        assert_eq!(
            sent.result,
            payload.len() as i32,
            "the datagram was sent whole"
        );

        let buf = r.take_refs(recv).into_iter().next().expect("one datagram");
        let seen = &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize];
        assert_eq!(
            seen.len(),
            payload.len(),
            "the datagram must not be truncated"
        );
        assert_eq!(seen, payload.as_slice());

        r.release(buf);
        let _ = r.submit(Op::Cancel { target: recv });
        r.unregister_external(ext);
        close(server);
        close(client);
    });
}

fn raw_udp() -> RawFd {
    let fd = unsafe {
        libc::socket(
            libc::AF_INET,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    assert!(fd >= 0, "raw udp socket");
    fd
}

fn close(fd: RawFd) {
    unsafe { libc::close(fd) };
}
