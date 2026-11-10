use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::error::Error;
use crate::message::MAGIC_COOKIE;

/// Encode `addr` in the STUN address wire format, XOR-obfuscated when `txid`
/// is present. IPv4 XORs the address with the cookie and the port with its top
/// half; IPv6 XORs the address with cookie‖transaction-id (RFC 8489 §14.2).
pub fn encode(addr: SocketAddr, txid: Option<&[u8; 12]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(20);
    out.push(0);
    out.push(if addr.is_ipv4() { 0x01 } else { 0x02 });
    out.extend_from_slice(&xor_port(addr.port(), txid).to_be_bytes());
    match addr.ip() {
        IpAddr::V4(v4) => out.extend_from_slice(&xor_v4(v4, txid).octets()),
        IpAddr::V6(v6) => out.extend_from_slice(&xor_v6(v6, txid).octets()),
    }
    out
}

/// Decode the STUN address wire format.
pub fn decode(value: &[u8], txid: Option<&[u8; 12]>) -> Result<SocketAddr, Error> {
    if value.len() < 4 {
        return Err(Error::BadAddress);
    }
    let port = u16::from_be_bytes([value[2], value[3]]);
    let port = xor_port(port, txid);
    match value[1] {
        0x01 if value.len() == 8 => {
            let raw = Ipv4Addr::new(value[4], value[5], value[6], value[7]);
            Ok(SocketAddr::new(IpAddr::V4(xor_v4(raw, txid)), port))
        }
        0x02 if value.len() == 20 => {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&value[4..20]);
            Ok(SocketAddr::new(
                IpAddr::V6(xor_v6(Ipv6Addr::from(raw), txid)),
                port,
            ))
        }
        _ => Err(Error::BadAddress),
    }
}

fn xor_port(port: u16, txid: Option<&[u8; 12]>) -> u16 {
    match txid {
        Some(_) => port ^ ((MAGIC_COOKIE >> 16) as u16),
        None => port,
    }
}

fn xor_v4(addr: Ipv4Addr, txid: Option<&[u8; 12]>) -> Ipv4Addr {
    if txid.is_none() {
        return addr;
    }
    let raw = u32::from(addr) ^ MAGIC_COOKIE;
    Ipv4Addr::from(raw)
}

fn xor_v6(addr: Ipv6Addr, txid: Option<&[u8; 12]>) -> Ipv6Addr {
    let Some(txid) = txid else {
        return addr;
    };
    let mut mask = [0u8; 16];
    mask[..4].copy_from_slice(&MAGIC_COOKIE.to_be_bytes());
    mask[4..].copy_from_slice(txid);
    let mut raw = addr.octets();
    for (byte, mask) in raw.iter_mut().zip(mask) {
        *byte ^= mask;
    }
    Ipv6Addr::from(raw)
}
