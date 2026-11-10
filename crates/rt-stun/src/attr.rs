use std::net::SocketAddr;

use crate::addr;
use crate::error::Error;

pub const MAPPED_ADDRESS: u16 = 0x0001;
pub const CHANGE_REQUEST: u16 = 0x0003;
pub const USERNAME: u16 = 0x0006;
pub const MESSAGE_INTEGRITY: u16 = 0x0008;
pub const ERROR_CODE: u16 = 0x0009;
pub const CHANNEL_NUMBER: u16 = 0x000c;
pub const LIFETIME: u16 = 0x000d;
pub const XOR_PEER_ADDRESS: u16 = 0x0012;
pub const DATA: u16 = 0x0013;
pub const REALM: u16 = 0x0014;
pub const NONCE: u16 = 0x0015;
pub const XOR_RELAYED_ADDRESS: u16 = 0x0016;
pub const REQUESTED_ADDRESS_FAMILY: u16 = 0x0017;
pub const EVEN_PORT: u16 = 0x0018;
pub const REQUESTED_TRANSPORT: u16 = 0x0019;
pub const DONT_FRAGMENT: u16 = 0x001a;
pub const MESSAGE_INTEGRITY_SHA256: u16 = 0x001c;
pub const PASSWORD_ALGORITHM: u16 = 0x001d;
pub const USERHASH: u16 = 0x001e;
pub const XOR_MAPPED_ADDRESS: u16 = 0x0020;
pub const RESERVATION_TOKEN: u16 = 0x0022;
pub const PRIORITY: u16 = 0x0024;
pub const USE_CANDIDATE: u16 = 0x0025;
pub const ICE_CONTROLLED: u16 = 0x8029;
pub const ICE_CONTROLLING: u16 = 0x802a;
pub const SOFTWARE: u16 = 0x8022;
pub const FINGERPRINT: u16 = 0x8028;
pub const RESPONSE_ORIGIN: u16 = 0x802b;
pub const OTHER_ADDRESS: u16 = 0x802c;

/// A STUN attribute. Unknown comprehension-optional attributes are preserved so
/// a decode/encode round-trip is lossless for forward-compatible extensions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attribute {
    MappedAddress(SocketAddr),
    XorMappedAddress(SocketAddr),
    Username(Vec<u8>),
    MessageIntegrity([u8; 20]),
    MessageIntegritySha256(Vec<u8>),
    Fingerprint(u32),
    ErrorCode { code: u16, reason: String },
    Software(String),
    Nonce(String),
    Realm(String),
    ChangeRequest { change_ip: bool, change_port: bool },
    ResponseOrigin(SocketAddr),
    OtherAddress(SocketAddr),
    ChannelNumber(u16),
    Lifetime(u32),
    XorPeerAddress(SocketAddr),
    Data(Vec<u8>),
    XorRelayedAddress(SocketAddr),
    RequestedTransport(u8),
    EvenPort { reserve: bool },
    ReservationToken([u8; 8]),
    RequestedAddressFamily(u8),
    Priority(u32),
    UseCandidate,
    IceControlled(u64),
    IceControlling(u64),
    Unknown(u16, Vec<u8>),
}

impl Attribute {
    pub fn kind(&self) -> u16 {
        match self {
            Attribute::MappedAddress(_) => MAPPED_ADDRESS,
            Attribute::XorMappedAddress(_) => XOR_MAPPED_ADDRESS,
            Attribute::Username(_) => USERNAME,
            Attribute::MessageIntegrity(_) => MESSAGE_INTEGRITY,
            Attribute::MessageIntegritySha256(_) => MESSAGE_INTEGRITY_SHA256,
            Attribute::Fingerprint(_) => FINGERPRINT,
            Attribute::ErrorCode { .. } => ERROR_CODE,
            Attribute::Software(_) => SOFTWARE,
            Attribute::Nonce(_) => NONCE,
            Attribute::Realm(_) => REALM,
            Attribute::ChangeRequest { .. } => CHANGE_REQUEST,
            Attribute::ResponseOrigin(_) => RESPONSE_ORIGIN,
            Attribute::OtherAddress(_) => OTHER_ADDRESS,
            Attribute::ChannelNumber(_) => CHANNEL_NUMBER,
            Attribute::Lifetime(_) => LIFETIME,
            Attribute::XorPeerAddress(_) => XOR_PEER_ADDRESS,
            Attribute::Data(_) => DATA,
            Attribute::XorRelayedAddress(_) => XOR_RELAYED_ADDRESS,
            Attribute::RequestedTransport(_) => REQUESTED_TRANSPORT,
            Attribute::EvenPort { .. } => EVEN_PORT,
            Attribute::ReservationToken(_) => RESERVATION_TOKEN,
            Attribute::RequestedAddressFamily(_) => REQUESTED_ADDRESS_FAMILY,
            Attribute::Priority(_) => PRIORITY,
            Attribute::UseCandidate => USE_CANDIDATE,
            Attribute::IceControlled(_) => ICE_CONTROLLED,
            Attribute::IceControlling(_) => ICE_CONTROLLING,
            Attribute::Unknown(kind, _) => *kind,
        }
    }

    /// Append the attribute to `out`, including the four-byte header and the
    /// padding to a four-byte boundary.
    pub fn encode(&self, txid: &[u8; 12], out: &mut Vec<u8>) -> Result<(), Error> {
        let value = self.value(txid)?;
        out.extend_from_slice(&self.kind().to_be_bytes());
        out.extend_from_slice(&(value.len() as u16).to_be_bytes());
        out.extend_from_slice(&value);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        Ok(())
    }

    fn value(&self, txid: &[u8; 12]) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        match self {
            Attribute::MappedAddress(a) => out = addr::encode(*a, None),
            Attribute::XorMappedAddress(a) => out = addr::encode(*a, Some(txid)),
            Attribute::ResponseOrigin(a) => out = addr::encode(*a, None),
            Attribute::OtherAddress(a) => out = addr::encode(*a, None),
            Attribute::XorPeerAddress(a) => out = addr::encode(*a, Some(txid)),
            Attribute::XorRelayedAddress(a) => out = addr::encode(*a, Some(txid)),
            Attribute::Username(v) => out = v.clone(),
            Attribute::MessageIntegrity(v) => out = v.to_vec(),
            Attribute::MessageIntegritySha256(v) => out = v.clone(),
            Attribute::Fingerprint(v) => out = v.to_be_bytes().to_vec(),
            Attribute::ErrorCode { code, reason } => {
                let class = (code / 100) & 0x7;
                let number = code % 100;
                out.extend_from_slice(&[0, 0]);
                out.extend_from_slice(&((class << 8) | number).to_be_bytes());
                out.extend_from_slice(reason.as_bytes());
            }
            Attribute::Software(v) | Attribute::Nonce(v) | Attribute::Realm(v) => {
                out = v.as_bytes().to_vec()
            }
            Attribute::ChangeRequest {
                change_ip,
                change_port,
            } => {
                let mut flags = 0u32;
                if *change_ip {
                    flags |= 0x04;
                }
                if *change_port {
                    flags |= 0x02;
                }
                out = flags.to_be_bytes().to_vec();
            }
            Attribute::ChannelNumber(v) => {
                out = v.to_be_bytes().to_vec();
                out.extend_from_slice(&[0, 0]);
            }
            Attribute::Lifetime(v) => out = v.to_be_bytes().to_vec(),
            Attribute::Data(v) => out = v.clone(),
            Attribute::RequestedTransport(v) => {
                out = vec![*v, 0, 0, 0];
            }
            Attribute::EvenPort { reserve } => out = vec![if *reserve { 0x80 } else { 0 }, 0, 0, 0],
            Attribute::ReservationToken(v) => out = v.to_vec(),
            Attribute::RequestedAddressFamily(v) => out = vec![*v, 0, 0, 0],
            Attribute::Priority(v) => out = v.to_be_bytes().to_vec(),
            Attribute::UseCandidate => {}
            Attribute::IceControlled(v) | Attribute::IceControlling(v) => {
                out = v.to_be_bytes().to_vec()
            }
            Attribute::Unknown(_, v) => out = v.clone(),
        }
        Ok(out)
    }
}

/// Decode one attribute value.
pub fn decode(kind: u16, value: &[u8], txid: &[u8; 12]) -> Result<Attribute, Error> {
    let attr = match kind {
        MAPPED_ADDRESS => Attribute::MappedAddress(addr::decode(value, None)?),
        XOR_MAPPED_ADDRESS => Attribute::XorMappedAddress(addr::decode(value, Some(txid))?),
        RESPONSE_ORIGIN => Attribute::ResponseOrigin(addr::decode(value, None)?),
        OTHER_ADDRESS => Attribute::OtherAddress(addr::decode(value, None)?),
        XOR_PEER_ADDRESS => Attribute::XorPeerAddress(addr::decode(value, Some(txid))?),
        XOR_RELAYED_ADDRESS => Attribute::XorRelayedAddress(addr::decode(value, Some(txid))?),
        USERNAME => Attribute::Username(value.to_vec()),
        MESSAGE_INTEGRITY if value.len() == 20 => {
            let mut tag = [0u8; 20];
            tag.copy_from_slice(value);
            Attribute::MessageIntegrity(tag)
        }
        MESSAGE_INTEGRITY_SHA256 if value.len() == 32 => {
            Attribute::MessageIntegritySha256(value.to_vec())
        }
        FINGERPRINT if value.len() == 4 => {
            Attribute::Fingerprint(u32::from_be_bytes([value[0], value[1], value[2], value[3]]))
        }
        ERROR_CODE if value.len() >= 4 => {
            let code = ((value[2] & 0x7) as u16 * 100) + value[3] as u16;
            Attribute::ErrorCode {
                code,
                reason: String::from_utf8_lossy(&value[4..]).into_owned(),
            }
        }
        SOFTWARE => Attribute::Software(String::from_utf8_lossy(value).into_owned()),
        NONCE => Attribute::Nonce(String::from_utf8_lossy(value).into_owned()),
        REALM => Attribute::Realm(String::from_utf8_lossy(value).into_owned()),
        CHANGE_REQUEST if value.len() == 4 => {
            let flags = u32::from_be_bytes([value[0], value[1], value[2], value[3]]);
            Attribute::ChangeRequest {
                change_ip: flags & 0x04 != 0,
                change_port: flags & 0x02 != 0,
            }
        }
        CHANNEL_NUMBER if value.len() == 4 => {
            Attribute::ChannelNumber(u16::from_be_bytes([value[0], value[1]]))
        }
        LIFETIME if value.len() == 4 => {
            Attribute::Lifetime(u32::from_be_bytes([value[0], value[1], value[2], value[3]]))
        }
        DATA => Attribute::Data(value.to_vec()),
        REQUESTED_TRANSPORT if value.len() == 4 => Attribute::RequestedTransport(value[0]),
        EVEN_PORT if value.len() == 4 => Attribute::EvenPort {
            reserve: value[0] & 0x80 != 0,
        },
        RESERVATION_TOKEN if value.len() == 8 => {
            let mut token = [0u8; 8];
            token.copy_from_slice(value);
            Attribute::ReservationToken(token)
        }
        REQUESTED_ADDRESS_FAMILY if value.len() == 4 => Attribute::RequestedAddressFamily(value[0]),
        PRIORITY if value.len() == 4 => {
            Attribute::Priority(u32::from_be_bytes([value[0], value[1], value[2], value[3]]))
        }
        USE_CANDIDATE if value.is_empty() => Attribute::UseCandidate,
        ICE_CONTROLLED if value.len() == 8 => Attribute::IceControlled(u64::from_be_bytes([
            value[0], value[1], value[2], value[3], value[4], value[5], value[6], value[7],
        ])),
        ICE_CONTROLLING if value.len() == 8 => Attribute::IceControlling(u64::from_be_bytes([
            value[0], value[1], value[2], value[3], value[4], value[5], value[6], value[7],
        ])),
        _ => {
            if kind < 0x8000 {
                return Err(Error::UnknownRequired(kind));
            }
            return Ok(Attribute::Unknown(kind, value.to_vec()));
        }
    };
    Ok(attr)
}

/// The value's padding boundary, for iterating raw attributes.
pub fn padded(len: usize) -> usize {
    (len + 3) & !3
}
