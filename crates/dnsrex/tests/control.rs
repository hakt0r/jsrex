use dnsrex::control::frame::{self, Ack, Kind, Status, Zone};

#[test]
fn a_frame_round_trips_through_encode_and_decode() {
    let bytes = frame::encode(Kind::Hello, b"shared-token").unwrap();
    let frame = frame::decode(&bytes).unwrap();
    assert_eq!(frame.kind, Kind::Hello);
    assert_eq!(frame.payload, b"shared-token");
}

#[test]
fn status_and_ack_payloads_round_trip() {
    let status = Status {
        seq: 7,
        cv: 11,
        serving_seq: 5,
    };
    assert_eq!(Status::decode(&status.encode()).unwrap(), status);

    let ack = Ack {
        seq: 9,
        cv: 13,
        applied: 2,
        epoch: 4,
    };
    assert_eq!(Ack::decode(&ack.encode()).unwrap(), ack);
}

#[test]
fn publish_payload_carries_if_seq_owner_and_data() {
    let payload = frame::publish_payload(42, "owner", "= www:192.0.2.1").unwrap();
    let (if_seq, owner, data) = frame::parse_publish(&payload).unwrap();
    assert_eq!(if_seq, 42);
    assert_eq!(owner, "owner");
    assert_eq!(data, "= www:192.0.2.1");
}

#[test]
fn zone_payloads_round_trip() {
    let zone = Zone {
        seq: 3,
        cv: 5,
        text: ". example.com:ns1:hostmaster:1:3600:600:86400:60\n".into(),
    };
    let bytes = zone.encode().unwrap();
    assert_eq!(Zone::decode(&bytes).unwrap(), zone);
    assert!(Zone::decode(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn zone_kinds_decode() {
    for kind in [Kind::ZoneReq, Kind::ZoneRep] {
        let bytes = frame::encode(kind, &[]).unwrap();
        assert_eq!(frame::decode(&bytes).unwrap().kind, kind);
    }
}

#[test]
fn malformed_frames_are_rejected() {
    let mut bad_magic = frame::encode(Kind::StatusReq, &[]).unwrap();
    bad_magic[0] = b'X';
    assert!(frame::decode(&bad_magic).is_err());

    let mut bad_version = frame::encode(Kind::StatusReq, &[]).unwrap();
    bad_version[4] = 9;
    assert!(frame::decode(&bad_version).is_err());

    let mut bad_kind = frame::encode(Kind::StatusReq, &[]).unwrap();
    bad_kind[5] = 99;
    assert!(frame::decode(&bad_kind).is_err());

    let truncated_header = frame::encode(Kind::StatusReq, &[]).unwrap();
    assert!(frame::decode(&truncated_header[..6]).is_err());

    let truncated_body = frame::encode(Kind::Segment, &[1, 2, 3]).unwrap();
    assert!(frame::decode(&truncated_body[..truncated_body.len() - 1]).is_err());

    let mut oversized = frame::encode(Kind::Segment, &[]).unwrap();
    let too_big = (frame::MAX_PAYLOAD as u32 + 1).to_le_bytes();
    oversized[8..12].copy_from_slice(&too_big);
    assert!(frame::decode(&oversized).is_err());
}

#[test]
fn oversize_payloads_are_never_encoded() {
    let oversized = vec![0u8; frame::MAX_PAYLOAD + 1];
    assert!(frame::encode(Kind::Segment, &oversized).is_err());
}

#[test]
fn short_payloads_are_rejected_by_their_decoders() {
    assert!(Status::decode(&[0u8; 8]).is_err());
    assert!(Ack::decode(&[0u8; 16]).is_err());
    assert!(frame::parse_publish(&[0u8; 9]).is_err());
}
