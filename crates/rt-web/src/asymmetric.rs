use std::io;

use ring::signature::KeyPair;
use ring::{rand, signature};

use crate::failed;
use crate::rng::os_rng;

const CURVE_P256: u32 = 1;
const CURVE_P384: u32 = 2;
const CURVE_X25519: u32 = 3;
const CURVE_P521: u32 = 4;

pub(crate) fn op_web_ecdsa_generate(curve: u32) -> Result<Vec<u8>, io::Error> {
    if curve == CURVE_P521 {
        return p521_generate();
    }
    let rng = rand::SystemRandom::new();
    let document = signature::EcdsaKeyPair::generate_pkcs8(ecdsa_signing_algorithm(curve)?, &rng)
        .map_err(|_| failed("ECDSA key generation failed"))?;
    Ok(document.as_ref().to_vec())
}

pub(crate) fn op_web_ec_public(curve: u32, pkcs8: &[u8]) -> Result<Vec<u8>, io::Error> {
    if curve == CURVE_P521 {
        return p521_public(pkcs8);
    }
    let rng = rand::SystemRandom::new();
    let key = signature::EcdsaKeyPair::from_pkcs8(ecdsa_signing_algorithm(curve)?, pkcs8, &rng)
        .map_err(|_| failed("invalid EC private key"))?;
    Ok(key.public_key().as_ref().to_vec())
}

pub(crate) fn op_web_ecdsa_sign(
    curve: u32,
    pkcs8: &[u8],
    message: &[u8],
) -> Result<Vec<u8>, io::Error> {
    if curve == CURVE_P521 {
        return p521_sign(pkcs8, message);
    }
    let rng = rand::SystemRandom::new();
    let key = signature::EcdsaKeyPair::from_pkcs8(ecdsa_signing_algorithm(curve)?, pkcs8, &rng)
        .map_err(|_| failed("invalid EC private key"))?;
    let signature = key
        .sign(&rng, message)
        .map_err(|_| failed("ECDSA signing failed"))?;
    Ok(signature.as_ref().to_vec())
}

pub(crate) fn op_web_ecdsa_verify(
    curve: u32,
    public: &[u8],
    message: &[u8],
    signature: &[u8],
) -> Result<bool, io::Error> {
    if curve == CURVE_P521 {
        return p521_verify(public, message, signature);
    }
    let key = signature::UnparsedPublicKey::new(ecdsa_verify_algorithm(curve)?, public);
    Ok(key.verify(message, signature).is_ok())
}

pub(crate) fn op_web_ed25519_generate() -> Result<Vec<u8>, io::Error> {
    let rng = rand::SystemRandom::new();
    let document = signature::Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| failed("Ed25519 key generation failed"))?;
    Ok(document.as_ref().to_vec())
}

pub(crate) fn op_web_ed25519_public(pkcs8: &[u8]) -> Result<Vec<u8>, io::Error> {
    let key = signature::Ed25519KeyPair::from_pkcs8(pkcs8)
        .map_err(|_| failed("invalid Ed25519 private key"))?;
    Ok(key.public_key().as_ref().to_vec())
}

pub(crate) fn op_web_ed25519_sign(pkcs8: &[u8], message: &[u8]) -> Result<Vec<u8>, io::Error> {
    let key = signature::Ed25519KeyPair::from_pkcs8(pkcs8)
        .map_err(|_| failed("invalid Ed25519 private key"))?;
    Ok(key.sign(message).as_ref().to_vec())
}

pub(crate) fn op_web_ed25519_verify(
    public: &[u8],
    message: &[u8],
    signature: &[u8],
) -> Result<bool, io::Error> {
    let key = signature::UnparsedPublicKey::new(&signature::ED25519, public);
    Ok(key.verify(message, signature).is_ok())
}

pub(crate) fn op_web_x25519_public(scalar: &[u8]) -> Result<Vec<u8>, io::Error> {
    let secret = x25519_dalek::StaticSecret::from(fixed(scalar)?);
    Ok(x25519_dalek::PublicKey::from(&secret).as_bytes().to_vec())
}

pub(crate) fn op_web_ec_derive(
    curve: u32,
    scalar: &[u8],
    peer: &[u8],
) -> Result<Vec<u8>, io::Error> {
    match curve {
        CURVE_P256 => ecdh_p256(scalar, peer),
        CURVE_P384 => ecdh_p384(scalar, peer),
        CURVE_P521 => ecdh_p521(scalar, peer),
        CURVE_X25519 => x25519(scalar, peer),
        _ => Err(failed("unsupported curve for key agreement")),
    }
}

fn p521_secret(pkcs8: &[u8]) -> Result<p521::SecretKey, io::Error> {
    use p521::pkcs8::DecodePrivateKey;
    p521::SecretKey::from_pkcs8_der(pkcs8).map_err(|_| failed("invalid EC private key"))
}

fn p521_generate() -> Result<Vec<u8>, io::Error> {
    use p521::elliptic_curve::Generate;
    use p521::pkcs8::EncodePrivateKey;
    let secret = p521::SecretKey::generate_from_rng(&mut os_rng());
    let document = secret
        .to_pkcs8_der()
        .map_err(|_| failed("ECDSA P-521 key generation failed"))?;
    Ok(document.as_bytes().to_vec())
}

fn p521_public(pkcs8: &[u8]) -> Result<Vec<u8>, io::Error> {
    use p521::elliptic_curve::sec1::ToSec1Point;
    let public = p521_secret(pkcs8)?.public_key();
    Ok(public.to_sec1_point(false).as_bytes().to_vec())
}

fn p521_sign(pkcs8: &[u8], message: &[u8]) -> Result<Vec<u8>, io::Error> {
    use p521::ecdsa::signature::Signer;
    use p521::ecdsa::{Signature, SigningKey};
    let scalar = p521_secret(pkcs8)?.to_bytes();
    let signing = SigningKey::from_slice(&scalar).map_err(|_| failed("invalid EC private key"))?;
    let signature = <SigningKey as Signer<Signature>>::sign(&signing, message);
    Ok(signature.to_bytes().to_vec())
}

fn p521_verify(public: &[u8], message: &[u8], signature: &[u8]) -> Result<bool, io::Error> {
    use p521::ecdsa::signature::Verifier;
    use p521::ecdsa::{Signature, VerifyingKey};
    let Ok(key) = VerifyingKey::from_sec1_bytes(public) else {
        return Ok(false);
    };
    let Ok(signature) = Signature::from_slice(signature) else {
        return Ok(false);
    };
    Ok(key.verify(message, &signature).is_ok())
}

fn ecdh_p256(scalar: &[u8], peer: &[u8]) -> Result<Vec<u8>, io::Error> {
    let secret =
        p256::SecretKey::from_slice(scalar).map_err(|_| failed("invalid P-256 private key"))?;
    let public =
        p256::PublicKey::from_sec1_bytes(peer).map_err(|_| failed("invalid P-256 public key"))?;
    let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), public.as_affine());
    Ok(shared.raw_secret_bytes().to_vec())
}

fn ecdh_p384(scalar: &[u8], peer: &[u8]) -> Result<Vec<u8>, io::Error> {
    let secret =
        p384::SecretKey::from_slice(scalar).map_err(|_| failed("invalid P-384 private key"))?;
    let public =
        p384::PublicKey::from_sec1_bytes(peer).map_err(|_| failed("invalid P-384 public key"))?;
    let shared = p384::ecdh::diffie_hellman(secret.to_nonzero_scalar(), public.as_affine());
    Ok(shared.raw_secret_bytes().to_vec())
}

fn ecdh_p521(scalar: &[u8], peer: &[u8]) -> Result<Vec<u8>, io::Error> {
    let secret =
        p521::SecretKey::from_slice(scalar).map_err(|_| failed("invalid P-521 private key"))?;
    let public =
        p521::PublicKey::from_sec1_bytes(peer).map_err(|_| failed("invalid P-521 public key"))?;
    let shared = p521::ecdh::diffie_hellman(secret.to_nonzero_scalar(), public.as_affine());
    Ok(shared.raw_secret_bytes().to_vec())
}

fn x25519(scalar: &[u8], peer: &[u8]) -> Result<Vec<u8>, io::Error> {
    let secret = x25519_dalek::StaticSecret::from(fixed(scalar)?);
    let public = x25519_dalek::PublicKey::from(fixed(peer)?);
    Ok(secret.diffie_hellman(&public).as_bytes().to_vec())
}

fn fixed(bytes: &[u8]) -> Result<[u8; 32], io::Error> {
    bytes
        .try_into()
        .map_err(|_| failed("X25519 keys must be 32 bytes"))
}

fn ecdsa_signing_algorithm(
    curve: u32,
) -> Result<&'static signature::EcdsaSigningAlgorithm, io::Error> {
    match curve {
        CURVE_P256 => Ok(&signature::ECDSA_P256_SHA256_FIXED_SIGNING),
        CURVE_P384 => Ok(&signature::ECDSA_P384_SHA384_FIXED_SIGNING),
        _ => Err(failed("unsupported EC curve")),
    }
}

fn ecdsa_verify_algorithm(
    curve: u32,
) -> Result<&'static signature::EcdsaVerificationAlgorithm, io::Error> {
    match curve {
        CURVE_P256 => Ok(&signature::ECDSA_P256_SHA256_FIXED),
        CURVE_P384 => Ok(&signature::ECDSA_P384_SHA384_FIXED),
        _ => Err(failed("unsupported EC curve")),
    }
}
