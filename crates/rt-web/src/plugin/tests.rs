use super::ops::*;
use rt_plugin::abi::{Arg, Bytes, Out, KIND_BOOL, KIND_BYTES, KIND_ERROR, KIND_JSON};

fn call(func: unsafe extern "C" fn(*const Arg, usize, *mut Out), args: &[Arg]) -> Out {
    let mut out = Out {
        kind: rt_plugin::KIND_UNIT,
        num: 0.0,
        wide: 0,
        bytes: Bytes::EMPTY,
    };
    // SAFETY: the test passes live args and a writable `out`.
    unsafe { func(args.as_ptr(), args.len(), &mut out) };
    out
}

fn bytes_arg(value: &'static [u8]) -> Arg {
    Arg {
        kind: KIND_BYTES,
        num: 0.0,
        wide: 0,
        bytes: Bytes::from_slice(value),
    }
}

fn text_arg(value: &'static [u8]) -> Arg {
    Arg {
        kind: rt_plugin::KIND_STR,
        num: 0.0,
        wide: 0,
        bytes: Bytes::from_slice(value),
    }
}

fn number_arg(value: f64) -> Arg {
    Arg {
        kind: rt_plugin::KIND_U32,
        num: value,
        wide: 0,
        bytes: Bytes::EMPTY,
    }
}

fn bool_arg(value: bool) -> Arg {
    Arg {
        kind: KIND_BOOL,
        num: if value { 1.0 } else { 0.0 },
        wide: 0,
        bytes: Bytes::EMPTY,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn digest_matches_sha256() {
    let out = call(op_web_digest, &[number_arg(2.0), bytes_arg(b"abc")]);
    assert_eq!(out.kind, KIND_BYTES);
    assert_eq!(
        // SAFETY: the returned bytes are alive for the duration of the test.
        hex(unsafe { out.bytes.as_slice() }),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn hmac_sign_then_verify() {
    let signed = call(
        op_web_hmac_sign,
        &[number_arg(2.0), bytes_arg(b"key"), bytes_arg(b"message")],
    );
    let tag: &'static [u8] = Box::leak(
        // SAFETY: the returned bytes are alive for the duration of the test.
        unsafe { signed.bytes.as_slice() }
            .to_vec()
            .into_boxed_slice(),
    );
    let verified = call(
        op_web_hmac_verify,
        &[
            number_arg(2.0),
            bytes_arg(b"key"),
            bytes_arg(b"message"),
            bytes_arg(tag),
        ],
    );
    assert_eq!(verified.kind, KIND_BOOL);
    assert_eq!(verified.num, 1.0);
}

#[test]
fn unknown_digest_is_the_native_error() {
    let out = call(op_web_digest, &[number_arg(9.0), bytes_arg(b"abc")]);
    assert_eq!(out.kind, KIND_ERROR);
    assert_eq!(
        // SAFETY: the returned bytes are alive for the duration of the test.
        unsafe { out.bytes.as_str() },
        "jsrex: unsupported digest algorithm"
    );
}

#[test]
fn compression_handle_round_trips() {
    let created = call(op_web_compress_new, &[number_arg(0.0), number_arg(3.0)]);
    assert_eq!(created.num, 1.0);
    let id = created.num;
    let first = call(
        op_web_compress_write,
        &[
            number_arg(id),
            bytes_arg(b"hello hello hello"),
            bool_arg(false),
        ],
    );
    assert_eq!(first.kind, KIND_BYTES);
    let last = call(
        op_web_compress_write,
        &[number_arg(id), bytes_arg(b""), bool_arg(true)],
    );
    assert_eq!(last.kind, KIND_BYTES);
    let disposed = call(op_web_compress_dispose, &[number_arg(id)]);
    assert_eq!(disposed.num, 1.0);
}

#[test]
fn html_parses_to_json() {
    let out = call(
        op_web_parse_html,
        &[
            bytes_arg(b"<p>hi</p>"),
            text_arg(b"fragment"),
            text_arg(b"http://www.w3.org/1999/xhtml"),
            text_arg(b"body"),
        ],
    );
    assert_eq!(out.kind, KIND_JSON);
    // SAFETY: the returned bytes are alive for the duration of the test.
    let value: serde_json::Value = serde_json::from_str(unsafe { out.bytes.as_str() }).unwrap();
    assert_eq!(value["kind"], "fragment");
}
