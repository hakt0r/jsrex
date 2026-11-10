//! `_jsrex_log` body = `cv u64 | payload`; kind 1 payload is a SQLite session
//! changeset, kind 2 is a lease record, kind 3 is `version u32 | sql`. The
//! `JSEXSEG` record carries `kind u8 | cv u64 | payload` under one synthetic key.

use std::io;

use crate::record::{Decoded, DecodedOp};

pub(crate) const KIND_CHANGESET: u8 = 1;
pub(crate) const KIND_LEASE: u8 = 2;
pub(crate) const KIND_MIGRATION: u8 = 3;

pub(crate) const RECORD_KEY: &[u8] = b"\x00jsrex/sql";

pub(crate) fn log_body(cv: u64, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&cv.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

pub(crate) fn log_parts(body: &[u8]) -> io::Result<(u64, &[u8])> {
    if body.len() < 8 {
        return Err(invalid("truncated sql log record"));
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&body[..8]);
    Ok((u64::from_le_bytes(bytes), &body[8..]))
}

pub(crate) fn wire_record(seq: u64, cv: u64, kind: u8, payload: &[u8]) -> Decoded {
    let mut value = Vec::with_capacity(9 + payload.len());
    value.push(kind);
    value.extend_from_slice(&cv.to_le_bytes());
    value.extend_from_slice(payload);
    Decoded {
        seq,
        cv,
        ops: vec![DecodedOp::Put(RECORD_KEY.to_vec(), value)],
    }
}

pub(crate) fn wire_parts(record: &Decoded) -> io::Result<(u8, u64, &[u8])> {
    let [DecodedOp::Put(key, value)] = record.ops.as_slice() else {
        return Err(invalid("sql record must carry exactly one payload"));
    };
    if key.as_slice() != RECORD_KEY {
        return Err(invalid("sql record has an unknown key"));
    }
    if value.len() < 9 {
        return Err(invalid("truncated sql record payload"));
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&value[1..9]);
    Ok((value[0], u64::from_le_bytes(bytes), &value[9..]))
}

pub(crate) fn encode_migration(version: u32, sql: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + sql.len());
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(sql.as_bytes());
    out
}

pub(crate) fn decode_migration(payload: &[u8]) -> io::Result<(u32, &str)> {
    if payload.len() < 4 {
        return Err(invalid("truncated migration record"));
    }
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&payload[..4]);
    let version = u32::from_le_bytes(bytes);
    let sql =
        std::str::from_utf8(&payload[4..]).map_err(|_| invalid("migration sql is not UTF-8"))?;
    Ok((version, sql))
}

pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-cells: {message}"))
}
