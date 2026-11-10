use std::net::SocketAddr;

use hmac::{Hmac, KeyInit, Mac};
use md5::Md5;
use sha1::Sha1;
use sha2::Sha256;

use crate::attr::{self, Attribute};
use crate::error::Error;

/// RFC 5389 magic cookie.
pub const MAGIC_COOKIE: u32 = 0x2112_a442;
/// The fixed header: type, length, cookie, transaction id.
pub const HEADER_LEN: usize = 20;
/// Type bit set on comprehension-required attributes.
pub const COMPREHENSION_REQUIRED: u16 = 0x8000;

/// STUN methods (the low bits of the type field).
pub mod method {
    pub const BINDING: u16 = 0x001;
    pub const ALLOCATE: u16 = 0x003;
    pub const REFRESH: u16 = 0x004;
    pub const SEND: u16 = 0x006;
    pub const DATA: u16 = 0x007;
    pub const CREATE_PERMISSION: u16 = 0x008;
    pub const CHANNEL_BIND: u16 = 0x009;
}

/// Message classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Request,
    Indication,
    Success,
    Error,
}

impl Class {
    fn bits(self) -> u16 {
        match self {
            Class::Request => 0,
            Class::Indication => 1,
            Class::Success => 2,
            Class::Error => 3,
        }
    }
}

/// A decoded STUN message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub method: u16,
    pub class: Class,
    pub transaction_id: [u8; 12],
    pub attributes: Vec<Attribute>,
}

impl Message {
    pub fn new(method: u16, class: Class, transaction_id: [u8; 12]) -> Self {
        Self {
            method,
            class,
            transaction_id,
            attributes: Vec::new(),
        }
    }

    /// A fresh, unpredictable transaction id.
    pub fn transaction_id() -> Result<[u8; 12], Error> {
        let mut id = [0u8; 12];
        getrandom::fill(&mut id).map_err(|e| Error::State(e.to_string()))?;
        Ok(id)
    }

    /// Encode the message, preserving any MESSAGE-INTEGRITY/FINGERPRINT
    /// attributes already present (a decode/encode round-trip).
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.encode_with(None, false)
    }

    /// Encode, appending a freshly computed MESSAGE-INTEGRITY when `key` is
    /// given and FINGERPRINT when `fingerprint` is set. Any stored security
    /// attributes are replaced rather than duplicated.
    pub fn encode_with(&self, key: Option<&[u8]>, fingerprint: bool) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(128);
        out.extend_from_slice(&type_field(self.method, self.class).to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        out.extend_from_slice(&self.transaction_id);
        for attribute in &self.attributes {
            if key.is_some()
                && matches!(
                    attribute,
                    Attribute::MessageIntegrity(_) | Attribute::MessageIntegritySha256(_)
                )
            {
                continue;
            }
            if fingerprint && matches!(attribute, Attribute::Fingerprint(_)) {
                continue;
            }
            attribute.encode(&self.transaction_id, &mut out)?;
        }
        if let Some(key) = key {
            append_integrity(&mut out, key)?;
        }
        if fingerprint {
            append_fingerprint(&mut out);
        }
        set_length(&mut out)?;
        Ok(out)
    }

    /// Decode one datagram. Unknown comprehension-required attributes are an
    /// error; unknown optional ones survive as [`Attribute::Unknown`].
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::Truncated);
        }
        let raw_type = u16::from_be_bytes([bytes[0], bytes[1]]);
        if raw_type & 0xc000 != 0 {
            return Err(Error::BadType);
        }
        let length = u16::from_be_bytes([bytes[2], bytes[3]]) as usize;
        if length % 4 != 0 || HEADER_LEN + length > bytes.len() {
            return Err(Error::BadLength);
        }
        if u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) != MAGIC_COOKIE {
            return Err(Error::BadCookie);
        }
        let mut transaction_id = [0u8; 12];
        transaction_id.copy_from_slice(&bytes[8..20]);
        let (method, class) = split_type(raw_type);
        let mut attributes = Vec::new();
        let mut at = HEADER_LEN;
        while at < HEADER_LEN + length {
            if at + 4 > bytes.len() {
                return Err(Error::Truncated);
            }
            let kind = u16::from_be_bytes([bytes[at], bytes[at + 1]]);
            let len = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
            let start = at + 4;
            let end = start.checked_add(len).ok_or(Error::BadLength)?;
            if end > HEADER_LEN + length || end > bytes.len() {
                return Err(Error::Truncated);
            }
            attributes.push(attr::decode(kind, &bytes[start..end], &transaction_id)?);
            at = start + attr::padded(len);
        }
        Ok(Self {
            method,
            class,
            transaction_id,
            attributes,
        })
    }

    pub fn get(&self, kind: u16) -> Option<&Attribute> {
        self.attributes.iter().find(|a| a.kind() == kind)
    }

    pub fn address(&self, kind: u16) -> Option<SocketAddr> {
        match self.get(kind)? {
            Attribute::MappedAddress(a) => Some(*a),
            Attribute::XorMappedAddress(a) => Some(*a),
            Attribute::ResponseOrigin(a) => Some(*a),
            Attribute::OtherAddress(a) => Some(*a),
            Attribute::XorPeerAddress(a) => Some(*a),
            Attribute::XorRelayedAddress(a) => Some(*a),
            _ => None,
        }
    }

    pub fn text(&self, kind: u16) -> Option<&str> {
        match self.get(kind)? {
            Attribute::Username(v) => std::str::from_utf8(v).ok(),
            Attribute::Software(v) | Attribute::Nonce(v) | Attribute::Realm(v) => Some(v),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<(u16, String)> {
        match self.get(attr::ERROR_CODE)? {
            Attribute::ErrorCode { code, reason } => Some((*code, reason.clone())),
            _ => None,
        }
    }
}

/// The long-term credential key: MD5(username ":" realm ":" password).
pub fn long_term_key(username: &str, realm: &str, password: &str) -> Vec<u8> {
    let mut hasher = Md5::new();
    use md5::Digest;
    hasher.update(username.as_bytes());
    hasher.update(b":");
    hasher.update(realm.as_bytes());
    hasher.update(b":");
    hasher.update(password.as_bytes());
    hasher.finalize().to_vec()
}

/// Verify a MESSAGE-INTEGRITY attribute over the raw datagram.
pub fn verify_integrity(raw: &[u8], key: &[u8]) -> Result<(), Error> {
    let (start, value) = find_attr(raw, attr::MESSAGE_INTEGRITY)?;
    let tag = signed_prefix(raw, start, 24)?;
    let mut mac = Hmac::<Sha1>::new_from_slice(key).map_err(|_| Error::Integrity)?;
    mac.update(&tag);
    mac.verify_slice(value).map_err(|_| Error::Integrity)
}

/// Verify a MESSAGE-INTEGRITY-SHA256 attribute over the raw datagram.
pub fn verify_integrity_sha256(raw: &[u8], key: &[u8]) -> Result<(), Error> {
    let (start, value) = find_attr(raw, attr::MESSAGE_INTEGRITY_SHA256)?;
    let tag_len = 4 + value.len();
    let prefix = signed_prefix(raw, start, tag_len)?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key).map_err(|_| Error::Integrity)?;
    mac.update(&prefix);
    mac.verify_slice(value).map_err(|_| Error::Integrity)
}

/// Verify a FINGERPRINT attribute over the raw datagram.
pub fn verify_fingerprint(raw: &[u8]) -> Result<(), Error> {
    let (start, value) = find_attr(raw, attr::FINGERPRINT)?;
    if value.len() != 4 {
        return Err(Error::Fingerprint);
    }
    let prefix = signed_prefix(raw, start, 8)?;
    let expected = crc32fast::hash(&prefix) ^ 0x5354_554e;
    let actual = u32::from_be_bytes([value[0], value[1], value[2], value[3]]);
    if expected == actual {
        Ok(())
    } else {
        Err(Error::Fingerprint)
    }
}

fn append_integrity(out: &mut Vec<u8>, key: &[u8]) -> Result<(), Error> {
    let length = (out.len() - HEADER_LEN + 24) as u16;
    out[2..4].copy_from_slice(&length.to_be_bytes());
    let mut mac = Hmac::<Sha1>::new_from_slice(key).map_err(|_| Error::Integrity)?;
    mac.update(out);
    let tag = mac.finalize().into_bytes();
    out.extend_from_slice(&attr::MESSAGE_INTEGRITY.to_be_bytes());
    out.extend_from_slice(&20u16.to_be_bytes());
    out.extend_from_slice(&tag);
    Ok(())
}

fn append_fingerprint(out: &mut Vec<u8>) {
    let length = (out.len() - HEADER_LEN + 8) as u16;
    out[2..4].copy_from_slice(&length.to_be_bytes());
    let crc = crc32fast::hash(out) ^ 0x5354_554e;
    out.extend_from_slice(&attr::FINGERPRINT.to_be_bytes());
    out.extend_from_slice(&4u16.to_be_bytes());
    out.extend_from_slice(&crc.to_be_bytes());
}

fn set_length(out: &mut [u8]) -> Result<(), Error> {
    let length = out.len().checked_sub(HEADER_LEN).ok_or(Error::BadLength)?;
    let length = u16::try_from(length).map_err(|_| Error::BadLength)?;
    out[2..4].copy_from_slice(&length.to_be_bytes());
    Ok(())
}

fn signed_prefix(raw: &[u8], attr_start: usize, attr_len: usize) -> Result<Vec<u8>, Error> {
    if raw.len() < HEADER_LEN || attr_start < HEADER_LEN || attr_start > raw.len() {
        return Err(Error::Truncated);
    }
    let length = attr_start - HEADER_LEN + attr_len;
    let length = u16::try_from(length).map_err(|_| Error::BadLength)?;
    let mut prefix = raw[..attr_start].to_vec();
    prefix[2..4].copy_from_slice(&length.to_be_bytes());
    Ok(prefix)
}

/// Find an attribute's header offset and value in a raw datagram.
fn find_attr(raw: &[u8], kind: u16) -> Result<(usize, &[u8]), Error> {
    if raw.len() < HEADER_LEN {
        return Err(Error::Truncated);
    }
    let length = u16::from_be_bytes([raw[2], raw[3]]) as usize;
    let mut at = HEADER_LEN;
    while at + 4 <= HEADER_LEN + length && at + 4 <= raw.len() {
        let found = u16::from_be_bytes([raw[at], raw[at + 1]]);
        let len = u16::from_be_bytes([raw[at + 2], raw[at + 3]]) as usize;
        let start = at + 4;
        let end = start.checked_add(len).ok_or(Error::BadLength)?;
        if end > raw.len() {
            return Err(Error::Truncated);
        }
        if found == kind {
            return Ok((at, &raw[start..end]));
        }
        at = start + attr::padded(len);
    }
    Err(Error::BadAttribute)
}

/// Combine a method and class into the 14-bit type field.
pub fn type_field(method: u16, class: Class) -> u16 {
    let class = class.bits();
    (method & 0x000f)
        | ((method & 0x0070) << 1)
        | ((method & 0x0f80) << 2)
        | ((class & 0x2) << 7)
        | ((class & 0x1) << 4)
}

/// Split the type field into its method and class.
pub fn split_type(raw: u16) -> (u16, Class) {
    let method = (raw & 0x000f) | ((raw & 0x00e0) >> 1) | ((raw & 0x3e00) >> 2);
    let class = match (((raw >> 7) & 0x2) | ((raw >> 4) & 0x1)) as u8 {
        0 => Class::Request,
        1 => Class::Indication,
        2 => Class::Success,
        _ => Class::Error,
    };
    (method, class)
}
