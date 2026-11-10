//! Snapshot wire format: `magic[8] = "JSEXSNAP"`, `version u32 = 1`,
//! `body_len u64`, `crc32 u32`, then the body. This module is a pure codec:
//! the bytes travel between replicas and are applied inside one redb write
//! transaction.

use std::collections::BTreeMap;
use std::io;

use crate::crc::crc32;
use crate::record::{MAX_KEY_LEN, MAX_VALUE_LEN};

const MAGIC: &[u8; 8] = b"JSEXSNAP";
const VERSION: u32 = 1;
const HEADER_LEN: usize = MAGIC.len() + 4 + 8 + 4;
const MAX_SNAPSHOT_LEN: usize = 512 << 20;

pub(crate) struct Snapshot {
    pub seq: u64,
    pub cv: u64,
    pub entries: BTreeMap<Vec<u8>, Vec<u8>>,
}

pub(crate) fn encode(snapshot: &Snapshot) -> io::Result<Vec<u8>> {
    let body = encode_body(snapshot)?;
    let mut out = Vec::with_capacity(HEADER_LEN + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    out.extend_from_slice(&crc32(&body).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

fn encode_body(snapshot: &Snapshot) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(&snapshot.seq.to_le_bytes());
    out.extend_from_slice(&snapshot.cv.to_le_bytes());
    let count = u64::try_from(snapshot.entries.len()).map_err(|_| invalid("too many entries"))?;
    out.extend_from_slice(&count.to_le_bytes());
    for (key, value) in &snapshot.entries {
        check_len(key.len(), MAX_KEY_LEN, "key")?;
        check_len(value.len(), MAX_VALUE_LEN, "value")?;
        let key_len = u64::try_from(key.len()).map_err(|_| invalid("length overflow"))?;
        let value_len = u64::try_from(value.len()).map_err(|_| invalid("length overflow"))?;
        out.extend_from_slice(&key_len.to_le_bytes());
        out.extend_from_slice(key);
        out.extend_from_slice(&value_len.to_le_bytes());
        out.extend_from_slice(value);
        if out.len() > MAX_SNAPSHOT_LEN {
            return Err(invalid(&format!(
                "snapshot exceeds {MAX_SNAPSHOT_LEN} bytes"
            )));
        }
    }
    Ok(out)
}

pub(crate) fn is_snapshot(data: &[u8]) -> bool {
    data.len() >= MAGIC.len() && &data[..MAGIC.len()] == MAGIC
}

pub(crate) fn decode(data: &[u8]) -> io::Result<Snapshot> {
    if data.len() < HEADER_LEN {
        return Err(invalid("truncated snapshot header"));
    }
    if &data[..MAGIC.len()] != MAGIC {
        return Err(invalid("bad snapshot magic"));
    }
    let version = u32::from_le_bytes(match data[MAGIC.len()..MAGIC.len() + 4].try_into() {
        Ok(bytes) => bytes,
        Err(_) => return Err(invalid("truncated snapshot header")),
    });
    if version != VERSION {
        return Err(invalid(&format!(
            "unsupported snapshot format version {version} (supported: {VERSION})"
        )));
    }
    let len_at = MAGIC.len() + 4;
    let body_len = u64::from_le_bytes(match data[len_at..len_at + 8].try_into() {
        Ok(bytes) => bytes,
        Err(_) => return Err(invalid("truncated snapshot header")),
    });
    let body_len = usize::try_from(body_len).map_err(|_| invalid("length overflow"))?;
    if body_len > MAX_SNAPSHOT_LEN {
        return Err(invalid("snapshot too large"));
    }
    if data.len() != HEADER_LEN + body_len {
        return Err(invalid("truncated or trailing snapshot bytes"));
    }
    let crc_at = len_at + 8;
    let crc = u32::from_le_bytes(match data[crc_at..crc_at + 4].try_into() {
        Ok(bytes) => bytes,
        Err(_) => return Err(invalid("truncated snapshot header")),
    });
    let body = &data[HEADER_LEN..];
    if crc32(body) != crc {
        return Err(invalid("snapshot checksum mismatch"));
    }
    let mut reader = Reader::new(body);
    let seq = reader.u64()?;
    let cv = reader.u64()?;
    let count = reader.len(usize::MAX, "entry count")?;
    let mut entries = BTreeMap::new();
    for _ in 0..count {
        let key_len = reader.len(MAX_KEY_LEN, "key")?;
        let key = reader.take(key_len)?.to_vec();
        let value_len = reader.len(MAX_VALUE_LEN, "value")?;
        let value = reader.take(value_len)?.to_vec();
        entries.insert(key, value);
    }
    if !reader.done() {
        return Err(invalid("trailing snapshot bytes"));
    }
    Ok(Snapshot { seq, cv, entries })
}

fn check_len(len: usize, max: usize, what: &str) -> io::Result<()> {
    if len > max {
        return Err(invalid(&format!("{what} exceeds {max} bytes")));
    }
    Ok(())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-cells: {message}"))
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn done(&self) -> bool {
        self.at == self.data.len()
    }

    fn take(&mut self, len: usize) -> io::Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(len)
            .ok_or_else(|| invalid("length overflow"))?;
        if end > self.data.len() {
            return Err(invalid("truncated snapshot"));
        }
        let slice = &self.data[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u64(&mut self) -> io::Result<u64> {
        let bytes = self.take(8)?;
        let mut buf = [0u8; 8];
        buf.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(buf))
    }

    fn len(&mut self, max: usize, what: &str) -> io::Result<usize> {
        let len = u64::from_le_bytes(match self.take(8)?.try_into() {
            Ok(bytes) => bytes,
            Err(_) => return Err(invalid("length overflow")),
        });
        let len = usize::try_from(len).map_err(|_| invalid("length overflow"))?;
        check_len(len, max, what)?;
        Ok(len)
    }
}
