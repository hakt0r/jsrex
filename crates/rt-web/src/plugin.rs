use rt_plugin::abi::{Bytes, OpDesc, PluginV1, ABI_VERSION};

use self::ops::*;

mod ops;

const BUILD_ID: &str = env!("JREX_BUILD_ID");

static OPS: [OpDesc; 32] = [
    OpDesc::slow(
        Bytes::from_slice(b"op_web_compress_new"),
        op_web_compress_new,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_compress_write"),
        op_web_compress_write,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_compress_dispose"),
        op_web_compress_dispose,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_image_decode"),
        op_web_image_decode,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_web_digest"), op_web_digest),
    OpDesc::slow(Bytes::from_slice(b"op_web_hmac_sign"), op_web_hmac_sign),
    OpDesc::slow(Bytes::from_slice(b"op_web_hmac_verify"), op_web_hmac_verify),
    OpDesc::slow(Bytes::from_slice(b"op_web_hkdf"), op_web_hkdf),
    OpDesc::slow(Bytes::from_slice(b"op_web_pbkdf2"), op_web_pbkdf2),
    OpDesc::slow(Bytes::from_slice(b"op_web_parse_html"), op_web_parse_html),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_aes_gcm_encrypt"),
        op_web_aes_gcm_encrypt,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_aes_gcm_decrypt"),
        op_web_aes_gcm_decrypt,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_aes_cbc_encrypt"),
        op_web_aes_cbc_encrypt,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_aes_cbc_decrypt"),
        op_web_aes_cbc_decrypt,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_web_aes_ctr"), op_web_aes_ctr),
    OpDesc::slow(Bytes::from_slice(b"op_web_aes_kw_wrap"), op_web_aes_kw_wrap),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_aes_kw_unwrap"),
        op_web_aes_kw_unwrap,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_ecdsa_generate"),
        op_web_ecdsa_generate,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_web_ec_public"), op_web_ec_public),
    OpDesc::slow(Bytes::from_slice(b"op_web_ecdsa_sign"), op_web_ecdsa_sign),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_ecdsa_verify"),
        op_web_ecdsa_verify,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_ed25519_generate"),
        op_web_ed25519_generate,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_ed25519_public"),
        op_web_ed25519_public,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_ed25519_sign"),
        op_web_ed25519_sign,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_ed25519_verify"),
        op_web_ed25519_verify,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_x25519_public"),
        op_web_x25519_public,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_web_ec_derive"), op_web_ec_derive),
    OpDesc::slow(Bytes::from_slice(b"op_web_rsa_sign"), op_web_rsa_sign),
    OpDesc::slow(Bytes::from_slice(b"op_web_rsa_verify"), op_web_rsa_verify),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_rsa_generate"),
        op_web_rsa_generate,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_rsa_oaep_encrypt"),
        op_web_rsa_oaep_encrypt,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_web_rsa_oaep_decrypt"),
        op_web_rsa_oaep_decrypt,
    ),
];

#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:web"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
#[path = "plugin/tests.rs"]
mod tests;
