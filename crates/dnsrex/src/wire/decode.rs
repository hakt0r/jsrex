use crate::name::Name;
use crate::record::OPT;

const HEADER_LEN: usize = 12;
const FLAG_QR: u16 = 0x8000;
const FLAG_OPCODE: u16 = 0x7800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edns {
    pub udp_size: u16,
    pub version: u8,
    pub do_bit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub id: u16,
    pub flags: u16,
    pub qname: Name,
    pub raw_qname: Name,
    pub qtype: u16,
    pub qclass: u16,
    pub edns: Option<Edns>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    Format { id: Option<u16> },
    NotImplemented { id: u16, flags: u16 },
}

pub fn decode(message: &[u8]) -> Result<Query, QueryError> {
    if message.len() < HEADER_LEN {
        return Err(QueryError::Format {
            id: be16(message, 0),
        });
    }
    let id = be16(message, 0).ok_or(QueryError::Format { id: None })?;
    let flags = be16(message, 2).ok_or(QueryError::Format { id: Some(id) })?;
    let qdcount = be16(message, 4).ok_or(QueryError::Format { id: Some(id) })?;
    let ancount = be16(message, 6).ok_or(QueryError::Format { id: Some(id) })?;
    let nscount = be16(message, 8).ok_or(QueryError::Format { id: Some(id) })?;
    let arcount = be16(message, 10).ok_or(QueryError::Format { id: Some(id) })?;
    if flags & FLAG_QR != 0 {
        return Err(QueryError::Format { id: Some(id) });
    }
    let opcode = (flags & FLAG_OPCODE) >> 11;
    if opcode != 0 {
        return Err(QueryError::NotImplemented { id, flags });
    }
    if qdcount != 1 || ancount != 0 || nscount != 0 || arcount > 1 {
        return Err(QueryError::Format { id: Some(id) });
    }

    let (raw_qname, used) = Name::from_wire_exact(message, HEADER_LEN)
        .map_err(|_| QueryError::Format { id: Some(id) })?;
    let qname = raw_qname.lower();
    let mut at = HEADER_LEN + used;
    let qtype = be16(message, at).ok_or(QueryError::Format { id: Some(id) })?;
    let qclass = be16(message, at + 2).ok_or(QueryError::Format { id: Some(id) })?;
    at += 4;

    let mut edns = None;
    if arcount == 1 {
        let (owner, used) = Name::from_wire(message, at)
            .map_err(|_| QueryError::Format { id: Some(id) })?;
        if owner != Name::root() {
            return Err(QueryError::Format { id: Some(id) });
        }
        at += used;
        let rtype = be16(message, at).ok_or(QueryError::Format { id: Some(id) })?;
        let class = be16(message, at + 2).ok_or(QueryError::Format { id: Some(id) })?;
        let ttl = be32(message, at + 4).ok_or(QueryError::Format { id: Some(id) })?;
        let rdlen = be16(message, at + 8).ok_or(QueryError::Format { id: Some(id) })? as usize;
        if rtype != OPT {
            return Err(QueryError::Format { id: Some(id) });
        }
        at += 10;
        let end = at
            .checked_add(rdlen)
            .ok_or(QueryError::Format { id: Some(id) })?;
        if end > message.len() {
            return Err(QueryError::Format { id: Some(id) });
        }
        let version = ((ttl >> 16) & 0xff) as u8;
        let do_bit = (ttl & 0x8000) != 0;
        edns = Some(Edns {
            udp_size: class.max(512),
            version,
            do_bit,
        });
        at = end;
    }
    if at != message.len() {
        return Err(QueryError::Format { id: Some(id) });
    }

    Ok(Query {
        id,
        flags,
        qname,
        raw_qname,
        qtype,
        qclass,
        edns,
    })
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    let chunk = bytes.get(at..at + 2)?;
    Some(u16::from_be_bytes([chunk[0], chunk[1]]))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    let chunk = bytes.get(at..at + 4)?;
    Some(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
}

