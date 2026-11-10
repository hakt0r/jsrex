use std::io;

use serde::Serialize;

use rt_plugin::abi::{Arg, Args, Out, Ret};

use crate::{asymmetric, compression, hash, html, image, rsa, symmetric};

pub(super) unsafe extern "C" fn op_web_compress_new(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    counted(
        &mut out,
        compression::op_web_compress_new(args.u32(0), args.u32(1)),
    );
}

pub(super) unsafe extern "C" fn op_web_compress_write(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        compression::op_web_compress_write(args.u32(0), args.bytes(1), args.bool(2)),
    );
}

pub(super) unsafe extern "C" fn op_web_compress_dispose(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    out.boolean(compression::op_web_compress_dispose(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_web_image_decode(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    serialized(&mut out, image::op_web_image_decode(args.bytes(0)));
}

pub(super) unsafe extern "C" fn op_web_digest(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(&mut out, hash::op_web_digest(args.u32(0), args.bytes(1)));
}

pub(super) unsafe extern "C" fn op_web_hmac_sign(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        hash::op_web_hmac_sign(args.u32(0), args.bytes(1), args.bytes(2)),
    );
}

pub(super) unsafe extern "C" fn op_web_hmac_verify(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    flag(
        &mut out,
        hash::op_web_hmac_verify(args.u32(0), args.bytes(1), args.bytes(2), args.bytes(3)),
    );
}

pub(super) unsafe extern "C" fn op_web_hkdf(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        hash::op_web_hkdf(
            args.u32(0),
            args.bytes(1),
            args.bytes(2),
            args.bytes(3),
            args.u32(4),
        ),
    );
}

pub(super) unsafe extern "C" fn op_web_pbkdf2(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        hash::op_web_pbkdf2(
            args.u32(0),
            args.bytes(1),
            args.bytes(2),
            args.u32(3),
            args.u32(4),
        ),
    );
}

pub(super) unsafe extern "C" fn op_web_parse_html(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    serialized(
        &mut out,
        html::op_web_parse_html(args.bytes(0), args.str(1), args.str(2), args.str(3)),
    );
}

pub(super) unsafe extern "C" fn op_web_aes_gcm_encrypt(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        symmetric::op_web_aes_gcm_encrypt(
            args.bytes(0),
            args.bytes(1),
            args.bytes(2),
            args.bytes(3),
        ),
    );
}

pub(super) unsafe extern "C" fn op_web_aes_gcm_decrypt(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        symmetric::op_web_aes_gcm_decrypt(
            args.bytes(0),
            args.bytes(1),
            args.bytes(2),
            args.bytes(3),
        ),
    );
}

pub(super) unsafe extern "C" fn op_web_aes_cbc_encrypt(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        symmetric::op_web_aes_cbc_encrypt(args.bytes(0), args.bytes(1), args.bytes(2)),
    );
}

pub(super) unsafe extern "C" fn op_web_aes_cbc_decrypt(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        symmetric::op_web_aes_cbc_decrypt(args.bytes(0), args.bytes(1), args.bytes(2)),
    );
}

pub(super) unsafe extern "C" fn op_web_aes_ctr(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        symmetric::op_web_aes_ctr(args.bytes(0), args.bytes(1), args.u32(2), args.bytes(3)),
    );
}

pub(super) unsafe extern "C" fn op_web_aes_kw_wrap(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        symmetric::op_web_aes_kw_wrap(args.bytes(0), args.bytes(1)),
    );
}

pub(super) unsafe extern "C" fn op_web_aes_kw_unwrap(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        symmetric::op_web_aes_kw_unwrap(args.bytes(0), args.bytes(1)),
    );
}

pub(super) unsafe extern "C" fn op_web_ecdsa_generate(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(&mut out, asymmetric::op_web_ecdsa_generate(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_web_ec_public(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        asymmetric::op_web_ec_public(args.u32(0), args.bytes(1)),
    );
}

pub(super) unsafe extern "C" fn op_web_ecdsa_sign(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        asymmetric::op_web_ecdsa_sign(args.u32(0), args.bytes(1), args.bytes(2)),
    );
}

pub(super) unsafe extern "C" fn op_web_ecdsa_verify(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    flag(
        &mut out,
        asymmetric::op_web_ecdsa_verify(args.u32(0), args.bytes(1), args.bytes(2), args.bytes(3)),
    );
}

pub(super) unsafe extern "C" fn op_web_ed25519_generate(
    _args: *const Arg,
    _count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies a writable `out`.
    let mut out = unsafe { Ret::new(out) };
    returned(&mut out, asymmetric::op_web_ed25519_generate());
}

pub(super) unsafe extern "C" fn op_web_ed25519_public(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(&mut out, asymmetric::op_web_ed25519_public(args.bytes(0)));
}

pub(super) unsafe extern "C" fn op_web_ed25519_sign(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        asymmetric::op_web_ed25519_sign(args.bytes(0), args.bytes(1)),
    );
}

pub(super) unsafe extern "C" fn op_web_ed25519_verify(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    flag(
        &mut out,
        asymmetric::op_web_ed25519_verify(args.bytes(0), args.bytes(1), args.bytes(2)),
    );
}

pub(super) unsafe extern "C" fn op_web_x25519_public(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(&mut out, asymmetric::op_web_x25519_public(args.bytes(0)));
}

pub(super) unsafe extern "C" fn op_web_ec_derive(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        asymmetric::op_web_ec_derive(args.u32(0), args.bytes(1), args.bytes(2)),
    );
}

pub(super) unsafe extern "C" fn op_web_rsa_sign(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        rsa::op_web_rsa_sign(
            args.u32(0),
            args.u32(1),
            args.u32(2),
            args.bytes(3),
            args.bytes(4),
        ),
    );
}

pub(super) unsafe extern "C" fn op_web_rsa_verify(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    flag(
        &mut out,
        rsa::op_web_rsa_verify(
            args.u32(0),
            args.u32(1),
            args.u32(2),
            args.bytes(3),
            args.bytes(4),
            args.bytes(5),
            args.bytes(6),
        ),
    );
}

pub(super) unsafe extern "C" fn op_web_rsa_generate(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        rsa::op_web_rsa_generate(args.u32(0), args.bytes(1)),
    );
}

pub(super) unsafe extern "C" fn op_web_rsa_oaep_encrypt(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        rsa::op_web_rsa_oaep_encrypt(args.u32(0), args.bytes(1), args.bytes(2), args.bytes(3)),
    );
}

pub(super) unsafe extern "C" fn op_web_rsa_oaep_decrypt(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    returned(
        &mut out,
        rsa::op_web_rsa_oaep_decrypt(args.u32(0), args.bytes(1), args.bytes(2)),
    );
}

fn returned(out: &mut Ret, result: Result<Vec<u8>, io::Error>) {
    match result {
        Ok(value) => out.bytes(&value),
        Err(error) => out.error(&error.to_string()),
    }
}

fn flag(out: &mut Ret, result: Result<bool, io::Error>) {
    match result {
        Ok(value) => out.boolean(value),
        Err(error) => out.error(&error.to_string()),
    }
}

fn counted(out: &mut Ret, result: Result<u32, io::Error>) {
    match result {
        Ok(value) => out.u32(value),
        Err(error) => out.error(&error.to_string()),
    }
}

fn serialized<T: Serialize>(out: &mut Ret, result: Result<T, io::Error>) {
    let json = result.and_then(|value| {
        serde_json::to_string(&value).map_err(|error| io::Error::other(error.to_string()))
    });
    match json {
        Ok(text) => out.json(&text),
        Err(error) => out.error(&error.to_string()),
    }
}
