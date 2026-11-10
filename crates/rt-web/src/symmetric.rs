use std::io;

use aes::cipher::typenum::U12;
use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Aes192, Aes256};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Aes256Gcm, AesGcm};

use crate::failed;

const AES_BLOCK: usize = 16;
const KW_IV: [u8; 8] = [0xa6; 8];

pub(crate) fn op_web_aes_gcm_encrypt(
    key: &[u8],
    iv: &[u8],
    aad: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, io::Error> {
    let nonce = gcm_nonce(iv)?;
    let sealed = match key.len() {
        16 => Aes128Gcm::new_from_slice(key)
            .map_err(invalid_key)?
            .encrypt(&nonce, Payload { msg: data, aad }),
        24 => AesGcm::<Aes192, U12>::new_from_slice(key)
            .map_err(invalid_key)?
            .encrypt(&nonce, Payload { msg: data, aad }),
        32 => Aes256Gcm::new_from_slice(key)
            .map_err(invalid_key)?
            .encrypt(&nonce, Payload { msg: data, aad }),
        _ => return Err(failed("invalid AES-GCM key length")),
    };
    sealed.map_err(|_| failed("AES-GCM encryption failed"))
}

pub(crate) fn op_web_aes_gcm_decrypt(
    key: &[u8],
    iv: &[u8],
    aad: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, io::Error> {
    let nonce = gcm_nonce(iv)?;
    let plain = match key.len() {
        16 => Aes128Gcm::new_from_slice(key)
            .map_err(invalid_key)?
            .decrypt(&nonce, Payload { msg: data, aad }),
        24 => AesGcm::<Aes192, U12>::new_from_slice(key)
            .map_err(invalid_key)?
            .decrypt(&nonce, Payload { msg: data, aad }),
        32 => Aes256Gcm::new_from_slice(key)
            .map_err(invalid_key)?
            .decrypt(&nonce, Payload { msg: data, aad }),
        _ => return Err(failed("invalid AES-GCM key length")),
    };
    plain.map_err(|_| failed("AES-GCM authentication failed"))
}

pub(crate) fn op_web_aes_cbc_encrypt(
    key: &[u8],
    iv: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, io::Error> {
    let cipher = AesCipher::new(key)?;
    cbc_encrypt(&cipher, iv, data)
}

pub(crate) fn op_web_aes_cbc_decrypt(
    key: &[u8],
    iv: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, io::Error> {
    let cipher = AesCipher::new(key)?;
    cbc_decrypt(&cipher, iv, data)
}

pub(crate) fn op_web_aes_ctr(
    key: &[u8],
    counter: &[u8],
    length: u32,
    data: &[u8],
) -> Result<Vec<u8>, io::Error> {
    let cipher = AesCipher::new(key)?;
    ctr_apply(&cipher, counter, length, data)
}

pub(crate) fn op_web_aes_kw_wrap(kek: &[u8], key: &[u8]) -> Result<Vec<u8>, io::Error> {
    let cipher = AesCipher::new(kek)?;
    kw_wrap(&cipher, key)
}

pub(crate) fn op_web_aes_kw_unwrap(kek: &[u8], wrapped: &[u8]) -> Result<Vec<u8>, io::Error> {
    let cipher = AesCipher::new(kek)?;
    kw_unwrap(&cipher, wrapped)
}

fn cbc_encrypt(cipher: &AesCipher, iv: &[u8], data: &[u8]) -> Result<Vec<u8>, io::Error> {
    let mut previous = block(iv)?;
    let mut out = data.to_vec();
    let pad = AES_BLOCK - (data.len() % AES_BLOCK);
    out.extend(std::iter::repeat_n(pad as u8, pad));
    for chunk in out.as_chunks_mut::<AES_BLOCK>().0 {
        let mut block = [0u8; AES_BLOCK];
        block.copy_from_slice(chunk);
        xor_block(&mut block, &previous);
        cipher.encrypt_block(&mut block);
        chunk.copy_from_slice(&block);
        previous = block;
    }
    Ok(out)
}

fn cbc_decrypt(cipher: &AesCipher, iv: &[u8], data: &[u8]) -> Result<Vec<u8>, io::Error> {
    if data.is_empty() || !data.len().is_multiple_of(AES_BLOCK) {
        return Err(failed(
            "AES-CBC ciphertext must be a non-empty multiple of 16 bytes",
        ));
    }
    let mut previous = block(iv)?;
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.as_chunks::<AES_BLOCK>().0 {
        let mut block = [0u8; AES_BLOCK];
        block.copy_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        xor_block(&mut block, &previous);
        previous.copy_from_slice(chunk);
        out.extend_from_slice(&block);
    }
    pkcs7_unpad(out)
}

fn ctr_apply(
    cipher: &AesCipher,
    counter: &[u8],
    length: u32,
    data: &[u8],
) -> Result<Vec<u8>, io::Error> {
    if !(1..=128).contains(&length) {
        return Err(failed("AES-CTR counter length must be 1..=128 bits"));
    }
    let mut counter = block(counter)?;
    let mut out = data.to_vec();
    for chunk in out.chunks_mut(AES_BLOCK) {
        let mut keystream = counter;
        cipher.encrypt_block(&mut keystream);
        for (byte, key) in chunk.iter_mut().zip(keystream.iter()) {
            *byte ^= *key;
        }
        increment_counter(&mut counter, length as usize);
    }
    Ok(out)
}

fn kw_wrap(cipher: &AesCipher, key: &[u8]) -> Result<Vec<u8>, io::Error> {
    let blocks = kw_blocks(key, 16)?;
    let n = blocks.len() as u64;
    let mut a = KW_IV;
    let mut r = blocks;
    for j in 0..6u64 {
        for (i, chunk) in r.iter_mut().enumerate() {
            let mut block = [0u8; AES_BLOCK];
            block[..8].copy_from_slice(&a);
            block[8..].copy_from_slice(chunk);
            cipher.encrypt_block(&mut block);
            a.copy_from_slice(&block[..8]);
            xor_u64(&mut a, n * j + i as u64 + 1);
            chunk.copy_from_slice(&block[8..]);
        }
    }
    let mut out = Vec::with_capacity(key.len() + 8);
    out.extend_from_slice(&a);
    for chunk in &r {
        out.extend_from_slice(chunk);
    }
    Ok(out)
}

fn kw_unwrap(cipher: &AesCipher, wrapped: &[u8]) -> Result<Vec<u8>, io::Error> {
    if wrapped.len() < 24 {
        return Err(failed("AES-KW ciphertext must be at least 24 bytes"));
    }
    let mut a = [0u8; 8];
    a.copy_from_slice(&wrapped[..8]);
    let mut r = kw_blocks(&wrapped[8..], 8)?;
    let n = r.len() as u64;
    for j in (0..6u64).rev() {
        for i in (0..n).rev() {
            let mut block = [0u8; AES_BLOCK];
            let mut top = a;
            xor_u64(&mut top, n * j + i + 1);
            block[..8].copy_from_slice(&top);
            block[8..].copy_from_slice(&r[i as usize]);
            cipher.decrypt_block(&mut block);
            a.copy_from_slice(&block[..8]);
            r[i as usize].copy_from_slice(&block[8..]);
        }
    }
    if a != KW_IV {
        return Err(failed("AES-KW integrity check failed"));
    }
    let mut out = Vec::with_capacity(r.len() * 8);
    for chunk in &r {
        out.extend_from_slice(chunk);
    }
    Ok(out)
}

fn kw_blocks(bytes: &[u8], min: usize) -> Result<Vec<[u8; 8]>, io::Error> {
    if bytes.len() < min || !bytes.len().is_multiple_of(8) {
        return Err(failed("AES-KW data must be a multiple of 8 bytes"));
    }
    Ok(bytes.as_chunks::<8>().0.to_vec())
}

// WebCrypto's `length` is the low counter bits that increment; the rest of the
// 128-bit block is a fixed prefix.
fn increment_counter(counter: &mut [u8; AES_BLOCK], length: usize) {
    let full = length / 8;
    let partial = length % 8;
    let start = AES_BLOCK - full - usize::from(partial > 0);
    for byte in counter[start..].iter_mut().rev() {
        let (value, carry) = byte.overflowing_add(1);
        *byte = value;
        if !carry {
            break;
        }
    }
    if partial > 0 {
        counter[start] &= (1u8 << partial) - 1;
    }
}

fn xor_u64(bytes: &mut [u8; 8], value: u64) {
    let value = value.to_be_bytes();
    for (byte, mask) in bytes.iter_mut().zip(value.iter()) {
        *byte ^= *mask;
    }
}

fn xor_block(block: &mut [u8], pad: &[u8]) {
    for (byte, mask) in block.iter_mut().zip(pad.iter()) {
        *byte ^= *mask;
    }
}

fn pkcs7_unpad(mut data: Vec<u8>) -> Result<Vec<u8>, io::Error> {
    let pad = *data
        .last()
        .ok_or_else(|| failed("empty AES-CBC plaintext"))? as usize;
    if pad == 0
        || pad > AES_BLOCK
        || pad > data.len()
        || data[data.len() - pad..].iter().any(|&b| b as usize != pad)
    {
        return Err(failed("invalid AES-CBC padding"));
    }
    data.truncate(data.len() - pad);
    Ok(data)
}

fn block(bytes: &[u8]) -> Result<[u8; AES_BLOCK], io::Error> {
    if bytes.len() != AES_BLOCK {
        return Err(failed("AES iv/counter must be 16 bytes"));
    }
    let mut out = [0u8; AES_BLOCK];
    out.copy_from_slice(bytes);
    Ok(out)
}

fn invalid_key<E>(_: E) -> io::Error {
    failed("invalid AES-GCM key")
}

fn gcm_nonce(iv: &[u8]) -> Result<Array<u8, U12>, io::Error> {
    Array::try_from(iv).map_err(|_| failed("AES-GCM iv must be 12 bytes"))
}

enum AesCipher {
    Aes128(Aes128),
    Aes192(Aes192),
    Aes256(Aes256),
}

impl AesCipher {
    fn new(key: &[u8]) -> Result<Self, io::Error> {
        match key.len() {
            16 => Aes128::new_from_slice(key).map(AesCipher::Aes128),
            24 => Aes192::new_from_slice(key).map(AesCipher::Aes192),
            32 => Aes256::new_from_slice(key).map(AesCipher::Aes256),
            _ => return Err(failed("AES keys must be 128, 192 or 256 bits")),
        }
        .map_err(|_| failed("invalid AES key"))
    }

    fn encrypt_block(&self, block: &mut [u8; AES_BLOCK]) {
        let block: &mut aes::Block = block.into();
        match self {
            AesCipher::Aes128(cipher) => cipher.encrypt_block(block),
            AesCipher::Aes192(cipher) => cipher.encrypt_block(block),
            AesCipher::Aes256(cipher) => cipher.encrypt_block(block),
        }
    }

    fn decrypt_block(&self, block: &mut [u8; AES_BLOCK]) {
        let block: &mut aes::Block = block.into();
        match self {
            AesCipher::Aes128(cipher) => cipher.decrypt_block(block),
            AesCipher::Aes192(cipher) => cipher.decrypt_block(block),
            AesCipher::Aes256(cipher) => cipher.decrypt_block(block),
        }
    }
}
