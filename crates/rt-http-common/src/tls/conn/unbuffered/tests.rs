use super::*;

fn config() -> crate::tls::ServerConfig {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
        .expect("generate cert");
    crate::tls::server_config(
        certified.cert.pem().as_bytes(),
        certified.signing_key.serialize_pem().as_bytes(),
    )
    .expect("server config")
}

fn garbage_record() -> Vec<u8> {
    vec![0x63, 0x03, 0x03, 0x00, 0x01, 0x00]
}

#[test]
fn a_fatal_record_is_not_processed_twice() {
    let mut conn = Unbuffered::new(config()).expect("connection");
    conn.read_tls(&mut &garbage_record()[..]).expect("read");

    let error = conn.process_new_packets();
    assert!(error.is_err(), "the garbage record must fail the handshake");
    assert!(conn.is_failed(), "the driver latches the failure");

    let mut wire = Vec::new();
    conn.write_tls(&mut wire).expect("flush the fatal alert");
    let alert_len = wire.len();
    assert!(alert_len > 0, "the first fatal alert must still be emitted");

    assert!(
        conn.process_new_packets().is_ok(),
        "a failed driver never touches the record stream again"
    );
    conn.write_tls(&mut wire)
        .expect("a second flush is harmless");
    assert_eq!(wire.len(), alert_len, "the fatal alert is emitted once");
    assert!(
        !conn.wants_write(),
        "nothing is left queued after the alert"
    );

    assert!(
        conn.read_tls(&mut &garbage_record()[..]).is_err(),
        "ciphertext is refused once the record layer is dead"
    );
    assert!(
        conn.write(b"late plaintext").is_err(),
        "plaintext is refused once the record layer is dead"
    );
    assert!(
        !conn.ready_for_kernel(),
        "a failed conn never moves to kTLS"
    );
    assert!(conn.into_kernel().is_err(), "nor gives up its secrets");
}
