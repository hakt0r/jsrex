use std::sync::Arc;

use dnsrex::name::Name;
use dnsrex::record::{A, AAAA, CNAME, SOA};
use dnsrex::server::{self, Shared, UdpListener};
use dnsrex::zone;

const DATA: &str = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= ns1.example.com:192.0.2.53
6 ns1.example.com:2001:db8::53
= www.example.com:192.0.2.80
6 www.example.com:2001:db8::80
C alias.example.com:www.example.com
+ web.example.com:192.0.2.81
@ example.com:mail.example.com:10
";

fn query(name: &str, qtype: u16) -> Vec<u8> {
    let name = Name::from_text(name).unwrap();
    query_wire(name.as_wire(), qtype)
}

fn query_wire(name: &[u8], qtype: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x1234u16.to_be_bytes());
    out.extend_from_slice(&0x0100u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out
}

fn query_edns(name: &str, qtype: u16, udp_size: u16) -> Vec<u8> {
    let mut out = query(name, qtype);
    out[10..12].copy_from_slice(&1u16.to_be_bytes());
    out.push(0);
    out.extend_from_slice(&41u16.to_be_bytes());
    out.extend_from_slice(&udp_size.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out
}

fn parse(bytes: &[u8]) -> (u16, u16, Vec<(u16, u32, Vec<u8>)>, u16) {
    let id = u16::from_be_bytes([bytes[0], bytes[1]]);
    let flags = u16::from_be_bytes([bytes[2], bytes[3]]);
    let qd = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let an = u16::from_be_bytes([bytes[6], bytes[7]]) as usize;
    let ns = u16::from_be_bytes([bytes[8], bytes[9]]) as usize;
    let mut at = 12;
    for _ in 0..qd {
        let (_, used) = Name::from_wire(bytes, at).unwrap();
        at += used + 4;
    }
    let mut answers = Vec::new();
    for _ in 0..(an + ns) {
        let (_, used) = Name::from_wire(bytes, at).unwrap();
        at += used;
        let rtype = u16::from_be_bytes([bytes[at], bytes[at + 1]]);
        let ttl = u32::from_be_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]);
        let len = u16::from_be_bytes([bytes[at + 8], bytes[at + 9]]) as usize;
        at += 10;
        answers.push((rtype, ttl, bytes[at..at + len].to_vec()));
        at += len;
    }
    (id, flags, answers, ns as u16)
}

#[tokio::test]
async fn udp_ipv4_answers_a_and_aaaa() {
    let db = zone::parse(DATA).unwrap();
    let shared = Arc::new(Shared::new(db));
    let listener = UdpListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr();
    let task = tokio::spawn(server::serve_udp(vec![listener], Arc::clone(&shared)));
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();

    client.send_to(&query("www.example.com", A), addr).await.unwrap();
    let mut buffer = [0u8; 2048];
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    let (id, flags, answers, _) = parse(&buffer[..len]);
    assert_eq!(id, 0x1234);
    assert_eq!(flags & 0x8400, 0x8400);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].0, A);
    assert_eq!(answers[0].2, vec![192, 0, 2, 80]);

    client
        .send_to(&query("www.example.com", AAAA), addr)
        .await
        .unwrap();
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    let (_, _, answers, _) = parse(&buffer[..len]);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].0, AAAA);

    shared.stop();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn udp_ipv6_listener() {
    let Ok(listener) = UdpListener::bind("[::1]:0".parse().unwrap()) else {
        return;
    };
    let addr = listener.local_addr();
    let shared = Arc::new(Shared::new(zone::parse(DATA).unwrap()));
    let task = tokio::spawn(server::serve_udp(vec![listener], Arc::clone(&shared)));
    let client = tokio::net::UdpSocket::bind("[::1]:0").await.unwrap();
    client.send_to(&query("www.example.com", A), addr).await.unwrap();
    let mut buffer = [0u8; 2048];
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    let (_, _, answers, _) = parse(&buffer[..len]);
    assert_eq!(answers.len(), 1);
    shared.stop();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn question_case_is_echoed() {
    let shared = Arc::new(Shared::new(zone::parse(DATA).unwrap()));
    let listener = UdpListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr();
    let task = tokio::spawn(server::serve_udp(vec![listener], Arc::clone(&shared)));
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    client
        .send_to(
            &query_wire(b"\x03WwW\x07Example\x03COM\0", A),
            addr,
        )
        .await
        .unwrap();
    let mut buffer = [0u8; 2048];
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    let (raw, _) = Name::from_wire_exact(&buffer[..len], 12).unwrap();
    assert_eq!(raw.to_text(), "WwW.Example.COM");
    shared.stop();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn tcp_answers_a() {
    let shared = Arc::new(Shared::new(zone::parse(DATA).unwrap()));
    let listener = server::bind_tcp("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(server::serve_tcp(vec![listener], Arc::clone(&shared)));
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let body = query("www.example.com", A);
    let mut framed = (body.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&body);
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    stream.write_all(&framed).await.unwrap();
    let mut length = [0u8; 2];
    stream.read_exact(&mut length).await.unwrap();
    let length = u16::from_be_bytes(length) as usize;
    let mut response = vec![0u8; length];
    stream.read_exact(&mut response).await.unwrap();
    let (_, flags, answers, _) = parse(&response);
    assert_eq!(flags & 0x8400, 0x8400);
    assert_eq!(answers[0].0, A);
    shared.stop();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn cname_chases_in_zone() {
    let shared = Arc::new(Shared::new(zone::parse(DATA).unwrap()));
    let listener = UdpListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr();
    let task = tokio::spawn(server::serve_udp(vec![listener], Arc::clone(&shared)));
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    client
        .send_to(&query("alias.example.com", A), addr)
        .await
        .unwrap();
    let mut buffer = [0u8; 2048];
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    let (_, _, answers, _) = parse(&buffer[..len]);
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[0].0, CNAME);
    assert_eq!(answers[1].0, A);
    shared.stop();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn udp_truncates_without_edns() {
    let mut data = String::from(
        ". example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60\n\
         & example.com:ns1.example.com\n",
    );
    for index in 0..6 {
        data.push_str(&format!("' big.example.com:\"{index}{}\"\n", "x".repeat(100)));
    }
    let shared = Arc::new(Shared::new(zone::parse(&data).unwrap()));
    let listener = UdpListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr();
    let task = tokio::spawn(server::serve_udp(vec![listener], Arc::clone(&shared)));
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut buffer = [0u8; 4096];

    client
        .send_to(&query("big.example.com", 16), addr)
        .await
        .unwrap();
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    assert!(len <= 512);
    let flags = u16::from_be_bytes([buffer[2], buffer[3]]);
    assert_ne!(flags & 0x0200, 0);

    client
        .send_to(&query_edns("big.example.com", 16, 1232), addr)
        .await
        .unwrap();
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    let (_, _, answers, _) = parse(&buffer[..len]);
    assert_eq!(answers.len(), 6);
    shared.stop();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn negative_answers_carry_soa() {
    let shared = Arc::new(Shared::new(zone::parse(DATA).unwrap()));
    let listener = UdpListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr();
    let task = tokio::spawn(server::serve_udp(vec![listener], Arc::clone(&shared)));
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    client
        .send_to(&query("missing.example.com", A), addr)
        .await
        .unwrap();
    let mut buffer = [0u8; 2048];
    let (len, _) = client.recv_from(&mut buffer).await.unwrap();
    let (_, flags, answers, authority) = parse(&buffer[..len]);
    assert_eq!(flags & 0x000f, 3);
    assert_eq!(authority, 1);
    assert_eq!(answers[0].0, SOA);
    assert_eq!(answers[0].1, 60);
    shared.stop();
    task.await.unwrap().unwrap();
}
