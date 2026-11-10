use aes_gcm::aead::{Aead, KeyInit, Nonce};
use aes_gcm::Aes256Gcm;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use crate::error::{Error, Result};

pub const KEY_BYTES: usize = 32;
const IV_BYTES: usize = 12;
const PREFIX: &str = "v1/";

pub fn random_key() -> Result<Vec<u8>> {
    let mut key = vec![0u8; KEY_BYTES];
    getrandom::fill(&mut key).map_err(|error| Error::Crypto(error.to_string()))?;
    Ok(key)
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn from_hex(text: &str) -> Result<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return Err(Error::Crypto(
            "master key has an odd number of hex digits".into(),
        ));
    }
    text.as_bytes()
        .chunks_exact(2)
        .map(|pair| parse_byte(pair).ok_or_else(|| Error::Crypto("master key is not hex".into())))
        .collect()
}

fn parse_byte(pair: &[u8]) -> Option<u8> {
    let high = (pair[0] as char).to_digit(16)?;
    let low = (pair[1] as char).to_digit(16)?;
    Some((high * 16 + low) as u8)
}

pub fn is_encrypted(value: &str) -> bool {
    value.starts_with(PREFIX)
}

pub fn encrypt(key: &[u8], value: &str) -> Result<String> {
    let cipher = new_cipher(key)?;
    let mut iv = [0u8; IV_BYTES];
    getrandom::fill(&mut iv).map_err(|error| Error::Crypto(error.to_string()))?;
    let ciphertext = cipher
        .encrypt(&Nonce::<Aes256Gcm>::from(iv), value.as_bytes())
        .map_err(|_| Error::Crypto("encryption failed".into()))?;
    let mut combined = Vec::with_capacity(IV_BYTES + ciphertext.len());
    combined.extend_from_slice(&iv);
    combined.extend_from_slice(&ciphertext);
    Ok(format!("{PREFIX}{}", STANDARD.encode(combined)))
}

pub fn decrypt(key: &[u8], value: &str) -> Result<String> {
    if !is_encrypted(value) {
        return Ok(value.to_string());
    }
    let combined = STANDARD
        .decode(&value[PREFIX.len()..])
        .map_err(|error| Error::Base64(error.to_string()))?;
    let Some((iv, ciphertext)) = combined.split_at_checked(IV_BYTES) else {
        return Err(Error::Crypto("secret payload is too short".into()));
    };
    let iv: [u8; IV_BYTES] = iv
        .try_into()
        .map_err(|_| Error::Crypto("secret payload has a bad nonce".into()))?;
    let cipher = new_cipher(key)?;
    let plaintext = cipher
        .decrypt(&Nonce::<Aes256Gcm>::from(iv), ciphertext)
        .map_err(|_| Error::Crypto("decryption failed (wrong key or corrupt value)".into()))?;
    String::from_utf8(plaintext).map_err(|error| Error::Crypto(error.to_string()))
}

fn new_cipher(key: &[u8]) -> Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|_| Error::Crypto("master key must be 32 bytes".into()))
}
