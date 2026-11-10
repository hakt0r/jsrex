use std::io;

use rsa::signature::{RandomizedSigner, SignatureEncoding, Signer, Verifier};
use rsa::{pkcs1v15, pss, BoxedUint, Oaep, RsaPrivateKey, RsaPublicKey};
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512};

use crate::failed;
use crate::rng::os_rng;

macro_rules! verify_pkcs1 {
    ($digest:ty, $public:expr, $msg:expr, $sig:expr) => {
        match pkcs1v15::Signature::try_from($sig) {
            Ok(signature) => pkcs1v15::VerifyingKey::<$digest>::new($public)
                .verify($msg, &signature)
                .is_ok(),
            Err(_) => false,
        }
    };
}

macro_rules! verify_pss {
    ($digest:ty, $public:expr, $salt:expr, $msg:expr, $sig:expr) => {
        match pss::Signature::try_from($sig) {
            Ok(signature) => pss::VerifyingKey::<$digest>::new_with_salt_len($public, $salt)
                .verify($msg, &signature)
                .is_ok(),
            Err(_) => false,
        }
    };
}

pub(crate) fn op_web_rsa_sign(
    hash: u32,
    scheme: u32,
    salt_len: u32,
    pkcs8: &[u8],
    message: &[u8],
) -> Result<Vec<u8>, io::Error> {
    use rsa::pkcs8::DecodePrivateKey;
    let salt = salt_len as usize;
    let mut rng = os_rng();
    let key =
        RsaPrivateKey::from_pkcs8_der(pkcs8).map_err(|_| failed("invalid RSA private key"))?;
    let signature = match (scheme, hash) {
        (1, 1) => pkcs1v15::SigningKey::<Sha1>::new(key)
            .sign(message)
            .to_vec(),
        (1, 2) => pkcs1v15::SigningKey::<Sha256>::new(key)
            .sign(message)
            .to_vec(),
        (1, 3) => pkcs1v15::SigningKey::<Sha384>::new(key)
            .sign(message)
            .to_vec(),
        (1, 4) => pkcs1v15::SigningKey::<Sha512>::new(key)
            .sign(message)
            .to_vec(),
        (2, 1) => pss::SigningKey::<Sha1>::new_with_salt_len(key, salt)
            .sign_with_rng(&mut rng, message)
            .to_vec(),
        (2, 2) => pss::SigningKey::<Sha256>::new_with_salt_len(key, salt)
            .sign_with_rng(&mut rng, message)
            .to_vec(),
        (2, 3) => pss::SigningKey::<Sha384>::new_with_salt_len(key, salt)
            .sign_with_rng(&mut rng, message)
            .to_vec(),
        (2, 4) => pss::SigningKey::<Sha512>::new_with_salt_len(key, salt)
            .sign_with_rng(&mut rng, message)
            .to_vec(),
        _ => return Err(failed("unsupported RSA parameters")),
    };
    Ok(signature)
}

pub(crate) fn op_web_rsa_verify(
    hash: u32,
    scheme: u32,
    salt_len: u32,
    modulus: &[u8],
    exponent: &[u8],
    message: &[u8],
    signature: &[u8],
) -> Result<bool, io::Error> {
    let public = public_key(modulus, exponent)?;
    let salt = salt_len as usize;
    let ok = match (scheme, hash) {
        (1, 1) => verify_pkcs1!(Sha1, public, message, signature),
        (1, 2) => verify_pkcs1!(Sha256, public, message, signature),
        (1, 3) => verify_pkcs1!(Sha384, public, message, signature),
        (1, 4) => verify_pkcs1!(Sha512, public, message, signature),
        (2, 1) => verify_pss!(Sha1, public, salt, message, signature),
        (2, 2) => verify_pss!(Sha256, public, salt, message, signature),
        (2, 3) => verify_pss!(Sha384, public, salt, message, signature),
        (2, 4) => verify_pss!(Sha512, public, salt, message, signature),
        _ => return Err(failed("unsupported RSA parameters")),
    };
    Ok(ok)
}

pub(crate) fn op_web_rsa_generate(bits: u32, exponent: &[u8]) -> Result<Vec<u8>, io::Error> {
    use rsa::pkcs8::EncodePrivateKey;
    let exponent = boxed_uint(exponent)?;
    let key = RsaPrivateKey::new_with_exp(&mut os_rng(), bits as usize, exponent)
        .map_err(|_| failed("RSA key generation failed"))?;
    let document = key
        .to_pkcs8_der()
        .map_err(|_| failed("RSA key encoding failed"))?;
    Ok(document.as_bytes().to_vec())
}

pub(crate) fn op_web_rsa_oaep_encrypt(
    hash: u32,
    modulus: &[u8],
    exponent: &[u8],
    message: &[u8],
) -> Result<Vec<u8>, io::Error> {
    let key = public_key(modulus, exponent)?;
    oaep_encrypt(&key, hash, message)
}

pub(crate) fn op_web_rsa_oaep_decrypt(
    hash: u32,
    pkcs8: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, io::Error> {
    use rsa::pkcs8::DecodePrivateKey;
    let key =
        RsaPrivateKey::from_pkcs8_der(pkcs8).map_err(|_| failed("invalid RSA private key"))?;
    match hash {
        1 => key.decrypt(Oaep::<Sha1>::new(), ciphertext),
        2 => key.decrypt(Oaep::<Sha256>::new(), ciphertext),
        3 => key.decrypt(Oaep::<Sha384>::new(), ciphertext),
        4 => key.decrypt(Oaep::<Sha512>::new(), ciphertext),
        _ => return Err(failed("unsupported RSA-OAEP hash")),
    }
    .map_err(|_| failed("RSA-OAEP decryption failed"))
}

fn oaep_encrypt(key: &RsaPublicKey, hash: u32, message: &[u8]) -> Result<Vec<u8>, io::Error> {
    let mut rng = os_rng();
    match hash {
        1 => key.encrypt(&mut rng, Oaep::<Sha1>::new(), message),
        2 => key.encrypt(&mut rng, Oaep::<Sha256>::new(), message),
        3 => key.encrypt(&mut rng, Oaep::<Sha384>::new(), message),
        4 => key.encrypt(&mut rng, Oaep::<Sha512>::new(), message),
        _ => return Err(failed("unsupported RSA-OAEP hash")),
    }
    .map_err(|_| failed("RSA-OAEP encryption failed"))
}

fn public_key(modulus: &[u8], exponent: &[u8]) -> Result<RsaPublicKey, io::Error> {
    let modulus = boxed_uint(modulus)?;
    let exponent = boxed_uint(exponent)?;
    RsaPublicKey::new(modulus, exponent).map_err(|_| failed("invalid RSA public key"))
}

fn boxed_uint(bytes: &[u8]) -> Result<BoxedUint, io::Error> {
    let precision = (bytes.len() * 8).max(1) as u32;
    BoxedUint::from_be_slice(bytes, precision).map_err(|_| failed("invalid RSA integer"))
}
