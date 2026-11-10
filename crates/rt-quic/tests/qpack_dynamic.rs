//! QPACK dynamic-table codec: insertion, reference encoding, and rejection of
//! blocked/invalid input. The codec is the one vendored inside `vendor/h3`.

use std::io::Cursor;

use h3::qpack::{decode_stateless, encode_stateless, Decoder, DecoderError, Encoder, HeaderField};

const TABLE_SIZE: usize = 4096;
const BLOCKED_STREAMS: usize = 100;

fn pair() -> (Encoder, Decoder) {
    let mut encoder = Encoder::default();
    let mut decoder = Decoder::default();
    encoder.set_max_size(TABLE_SIZE).expect("encoder capacity");
    encoder
        .set_max_blocked(BLOCKED_STREAMS)
        .expect("encoder blocked limit");
    decoder.set_max_size(TABLE_SIZE).expect("decoder capacity");
    decoder
        .set_max_blocked(BLOCKED_STREAMS)
        .expect("decoder blocked limit");
    (encoder, decoder)
}

fn fields() -> Vec<HeaderField> {
    vec![
        HeaderField::new(":status", "200"),
        HeaderField::new("x-dynamic-header", "a-value-long-enough-to-matter"),
        HeaderField::new("x-dynamic-header", "a-value-long-enough-to-matter"),
    ]
}

fn encode(encoder: &mut Encoder, stream_id: u64, fields: Vec<HeaderField>) -> (Vec<u8>, Vec<u8>) {
    let mut block = Vec::new();
    let mut instructions = Vec::new();
    let (_, _) = encoder
        .encode(stream_id, &mut block, &mut instructions, fields)
        .expect("encode");
    (block, instructions)
}

fn decode(decoder: &Decoder, block: &[u8]) -> h3::qpack::Decoded {
    decoder
        .decode_header(&mut Cursor::new(block))
        .expect("decode")
}

#[test]
fn second_block_references_the_dynamic_table() {
    let (mut encoder, mut decoder) = pair();
    let (first, inserts) = encode(&mut encoder, 0, fields());

    let mut feed = Cursor::new(&inserts[..]);
    let mut ack = Vec::new();
    decoder
        .on_encoder_recv(&mut feed, &mut ack)
        .expect("decoder applies inserts");

    let decoded_first = decode(&decoder, &first);
    assert_eq!(decoded_first.fields, fields());
    assert!(
        decoded_first.dyn_ref,
        "first block must reference the insert"
    );

    let (second, inserts_again) = encode(&mut encoder, 4, fields());
    assert!(
        inserts_again.is_empty(),
        "second block must add no table entries"
    );

    let mut stateless = Vec::new();
    encode_stateless(&mut stateless, fields()).expect("stateless encode");
    assert!(
        second.len() < stateless.len(),
        "reference block ({}) must beat stateless ({})",
        second.len(),
        stateless.len()
    );

    let decoded_second = decode(&decoder, &second);
    assert_eq!(decoded_second.fields, fields());
    assert!(
        decoded_second.dyn_ref,
        "second block is encoded by reference"
    );
}

#[test]
fn references_without_inserts_are_blocked_not_panicked() {
    let (mut encoder, _decoder) = pair();
    let (block, _inserts) = encode(&mut encoder, 0, fields());

    let mut fresh = Decoder::default();
    fresh.set_max_size(TABLE_SIZE).expect("capacity");
    fresh
        .set_max_blocked(BLOCKED_STREAMS)
        .expect("blocked limit");

    match fresh.decode_header(&mut Cursor::new(&block[..])) {
        Err(DecoderError::MissingRefs(_)) => {}
        other => panic!("expected MissingRefs, got {:?}", other),
    }
    assert!(matches!(
        decode_stateless(&mut Cursor::new(&block[..]), u64::MAX),
        Err(DecoderError::MissingRefs(_))
    ));
}

#[test]
fn invalid_capacity_and_blocked_limits_are_errors() {
    let mut encoder = Encoder::default();
    let mut decoder = Decoder::default();

    assert!(encoder.set_max_size(1_073_741_824).is_err());
    assert!(decoder.set_max_size(1_073_741_824).is_err());
    assert!(encoder.set_max_blocked(65_535).is_err());
    assert!(decoder.set_max_blocked(65_535).is_err());
}

#[test]
fn zero_capacity_never_inserts() {
    let mut encoder = Encoder::default();
    let mut decoder = Decoder::default();
    encoder.set_max_size(0).expect("capacity");
    encoder.set_max_blocked(BLOCKED_STREAMS).expect("blocked");
    decoder.set_max_size(0).expect("capacity");

    let (block, instructions) = encode(&mut encoder, 0, fields());
    assert!(instructions.is_empty(), "capacity 0 must not insert");
    let mut feed = Cursor::new(&instructions[..]);
    let mut ack = Vec::new();
    decoder
        .on_encoder_recv(&mut feed, &mut ack)
        .expect("no instructions");

    let decoded = decode(&decoder, &block);
    assert_eq!(decoded.fields, fields());
    assert!(!decoded.dyn_ref);
}
