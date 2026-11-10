use std::io;
use std::num::NonZeroU32;

use ring::{digest, hkdf, hmac, pbkdf2};

use crate::failed;

pub(crate) fn op_web_digest(algorithm: u32, data: &[u8]) -> Result<Vec<u8>, io::Error> {
    let digest = digest_algorithm(algorithm)?;
    Ok(ring::digest::digest(digest, data).as_ref().to_vec())
}

pub(crate) fn op_web_hmac_sign(
    hash: u32,
    key: &[u8],
    message: &[u8],
) -> Result<Vec<u8>, io::Error> {
    let key = hmac::Key::new(hmac_algorithm(hash)?, key);
    Ok(hmac::sign(&key, message).as_ref().to_vec())
}

pub(crate) fn op_web_hmac_verify(
    hash: u32,
    key: &[u8],
    message: &[u8],
    tag: &[u8],
) -> Result<bool, io::Error> {
    let key = hmac::Key::new(hmac_algorithm(hash)?, key);
    Ok(hmac::verify(&key, message, tag).is_ok())
}

pub(crate) fn op_web_hkdf(
    hash: u32,
    key: &[u8],
    salt: &[u8],
    info: &[u8],
    length: u32,
) -> Result<Vec<u8>, io::Error> {
    let prk = hkdf::Salt::new(hkdf_algorithm(hash)?, salt).extract(key);
    let mut out = vec![0u8; length as usize];
    prk.expand(&[info], HkdfLen(out.len()))
        .map_err(|_| failed("HKDF expand failed"))?
        .fill(&mut out)
        .map_err(|_| failed("HKDF expand failed"))?;
    Ok(out)
}

pub(crate) fn op_web_pbkdf2(
    hash: u32,
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    length: u32,
) -> Result<Vec<u8>, io::Error> {
    let iterations =
        NonZeroU32::new(iterations).ok_or_else(|| failed("PBKDF2 iterations must be positive"))?;
    let mut out = vec![0u8; length as usize];
    pbkdf2::derive(
        pbkdf2_algorithm(hash)?,
        iterations,
        salt,
        password,
        &mut out,
    );
    Ok(out)
}

fn digest_algorithm(id: u32) -> Result<&'static digest::Algorithm, io::Error> {
    match id {
        1 => Ok(&digest::SHA1_FOR_LEGACY_USE_ONLY),
        2 => Ok(&digest::SHA256),
        3 => Ok(&digest::SHA384),
        4 => Ok(&digest::SHA512),
        _ => Err(failed("unsupported digest algorithm")),
    }
}

fn hmac_algorithm(id: u32) -> Result<hmac::Algorithm, io::Error> {
    match id {
        1 => Ok(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY),
        2 => Ok(hmac::HMAC_SHA256),
        3 => Ok(hmac::HMAC_SHA384),
        4 => Ok(hmac::HMAC_SHA512),
        _ => Err(failed("unsupported HMAC hash")),
    }
}

fn hkdf_algorithm(id: u32) -> Result<hkdf::Algorithm, io::Error> {
    match id {
        1 => Ok(hkdf::HKDF_SHA1_FOR_LEGACY_USE_ONLY),
        2 => Ok(hkdf::HKDF_SHA256),
        3 => Ok(hkdf::HKDF_SHA384),
        4 => Ok(hkdf::HKDF_SHA512),
        _ => Err(failed("unsupported HKDF hash")),
    }
}

fn pbkdf2_algorithm(id: u32) -> Result<pbkdf2::Algorithm, io::Error> {
    match id {
        1 => Ok(pbkdf2::PBKDF2_HMAC_SHA1),
        2 => Ok(pbkdf2::PBKDF2_HMAC_SHA256),
        3 => Ok(pbkdf2::PBKDF2_HMAC_SHA384),
        4 => Ok(pbkdf2::PBKDF2_HMAC_SHA512),
        _ => Err(failed("unsupported PBKDF2 hash")),
    }
}

struct HkdfLen(usize);

impl hkdf::KeyType for HkdfLen {
    fn len(&self) -> usize {
        self.0
    }
}
