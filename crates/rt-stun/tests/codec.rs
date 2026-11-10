use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use rt_stun::attr::{self, Attribute};
use rt_stun::message::{self, Class, Message};

const PASSWORD: &[u8] = b"VOkJxbRl1RmTxUk/WvJxBt";

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text
        .split_whitespace()
        .flat_map(|part| {
            part.as_bytes().chunks_exact(2).map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("0"), 16).unwrap_or(0)
            })
        })
        .collect();
    digits
}

#[test]
fn rfc5769_sample_request_verifies() {
    let raw = hex("00 01 00 58 21 12 a4 42 b7 e7 a7 01 bc 34 d6 86 fa 87 df ae
         80 22 00 10 53 54 55 4e 20 74 65 73 74 20 63 6c 69 65 6e 74
         00 24 00 04 6e 00 01 ff
         80 29 00 08 93 2f f9 b1 51 26 3b 36
         00 06 00 09 65 76 74 6a 3a 68 36 76 59 20 20 20
         00 08 00 14 9a ea a7 0c bf d8 cb 56 78 1e f2 b5 b2 d3 f2 49 c1 b5 71 a2
         80 28 00 04 e5 7a 3b cf");
    let message = Message::decode(&raw).expect("decode");
    assert_eq!(message.class, Class::Request);
    assert_eq!(message.method, message::method::BINDING);
    assert_eq!(
        message.transaction_id,
        [0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae]
    );
    message::verify_integrity(&raw, PASSWORD).expect("integrity");
    message::verify_fingerprint(&raw).expect("fingerprint");
}

#[test]
fn rfc5769_ipv4_response_verifies() {
    let raw = hex("01 01 00 3c 21 12 a4 42 b7 e7 a7 01 bc 34 d6 86 fa 87 df ae
         80 22 00 0b 74 65 73 74 20 76 65 63 74 6f 72 20
         00 20 00 08 00 01 a1 47 e1 12 a6 43
         00 08 00 14 2b 91 f5 99 fd 9e 90 c3 8c 74 89 f9 2a f9 ba 53 f0 6b e7 d7
         80 28 00 04 c0 7d 4c 96");
    let message = Message::decode(&raw).expect("decode");
    let mapped = message
        .address(attr::XOR_MAPPED_ADDRESS)
        .expect("xor mapped");
    assert_eq!(
        mapped,
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), 32853)
    );
    message::verify_integrity(&raw, PASSWORD).expect("integrity");
    message::verify_fingerprint(&raw).expect("fingerprint");
}

#[test]
fn rfc5769_ipv6_response_verifies() {
    let raw = hex("01 01 00 48 21 12 a4 42 b7 e7 a7 01 bc 34 d6 86 fa 87 df ae
         80 22 00 0b 74 65 73 74 20 76 65 63 74 6f 72 20
         00 20 00 14 00 02 a1 47 01 13 a9 fa a5 d3 f1 79 bc 25 f4 b5 be d2 b9 d9
         00 08 00 14 a3 82 95 4e 4b e6 7b f1 17 84 c9 7c 82 92 c2 75 bf e3 ed 41
         80 28 00 04 c8 fb 0b 4c");
    let message = Message::decode(&raw).expect("decode");
    let mapped = message
        .address(attr::XOR_MAPPED_ADDRESS)
        .expect("xor mapped");
    let expected = SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(
            0x2001, 0xdb8, 0x1234, 0x5678, 0x11, 0x2233, 0x4455, 0x6677,
        )),
        32853,
    );
    assert_eq!(mapped, expected);
    message::verify_integrity(&raw, PASSWORD).expect("integrity");
    message::verify_fingerprint(&raw).expect("fingerprint");
}

#[test]
fn xor_addresses_round_trip_for_both_families() {
    let txid = [1u8; 12];
    for address in [
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)), 4242),
        SocketAddr::new(
            IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 3, 4, 5, 6)),
            65535,
        ),
    ] {
        let encoded = rt_stun::addr::encode(address, Some(&txid));
        assert_eq!(rt_stun::addr::decode(&encoded, Some(&txid)), Ok(address));
    }
}

#[test]
fn encode_with_integrity_and_fingerprint_verifies() {
    let mut message = Message::new(message::method::BINDING, Class::Request, [9; 12]);
    message
        .attributes
        .push(Attribute::Software("jsrex test".to_string()));
    message
        .attributes
        .push(Attribute::Username(b"alice".to_vec()));
    let raw = message.encode_with(Some(b"secret"), true).expect("encode");
    let decoded = Message::decode(&raw).expect("decode");
    assert_eq!(decoded.method, message::method::BINDING);
    assert_eq!(decoded.text(attr::USERNAME), Some("alice"));
    message::verify_integrity(&raw, b"secret").expect("integrity");
    message::verify_fingerprint(&raw).expect("fingerprint");
    message::verify_integrity(&raw, b"wrong").expect_err("wrong key must fail");
}

#[test]
fn unknown_required_attribute_is_rejected() {
    let raw = hex("00 01 00 08 21 12 a4 42 01 02 03 04 05 06 07 08 09 0a 0b 0c
         0f 0f 00 04 00 00 00 00");
    assert_eq!(
        Message::decode(&raw),
        Err(rt_stun::Error::UnknownRequired(0x0f0f))
    );
}

#[test]
fn error_code_round_trips() {
    let mut message = Message::new(message::method::ALLOCATE, Class::Error, [3; 12]);
    message.attributes.push(Attribute::ErrorCode {
        code: 437,
        reason: "Allocation Mismatch".to_string(),
    });
    let raw = message.encode().expect("encode");
    let decoded = Message::decode(&raw).expect("decode");
    assert_eq!(
        decoded.error(),
        Some((437, "Allocation Mismatch".to_string()))
    );
}

#[test]
fn long_term_key_is_md5_of_username_realm_password() {
    let key = rt_stun::long_term_key("user", "realm", "pass");
    assert_eq!(
        key,
        vec![
            0x84, 0x93, 0xfb, 0xc5, 0x3b, 0xa5, 0x82, 0xfb, 0x4c, 0x04, 0x4c, 0x45, 0x6b, 0xdc,
            0x40, 0xeb,
        ]
    );
}

#[test]
fn client_server_codec_handshake() {
    use std::time::Instant;
    let options = rt_stun::ClientOptions::default();
    let mut client = rt_stun::BindingClient::new(options).unwrap();
    let request = client.request().unwrap();
    assert!(Message::decode(&request).is_ok());
    let mut server = rt_stun::BindingServer::new(rt_stun::ServerConfig::default());
    let from: SocketAddr = "127.0.0.1:5555".parse().unwrap();
    let response = server
        .handle(&request, from, from, Instant::now())
        .expect("response");
    match client.handle(&response).unwrap() {
        rt_stun::Progress::Bound(binding) => assert_eq!(binding.mapped, from),
        other => panic!("unexpected {other:?}"),
    }
}
