//! One-time import of the pre-redb `log.bin` into a fresh `cell.redb`.
//!
//! The old engine appended `JSEXLOG\0` + version, then framed records
//! (`len u32 | crc32 u32 | body`), and folded them into memory on open. redb
//! replaced that engine; an existing deployment still has only `log.bin`, so
//! its state would read as empty. The import runs only when the redb database
//! has no data yet, replays the log's final state into one redb transaction,
//! and leaves `log.bin` untouched for rollback.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use crate::crc::crc32;
use crate::record::{self, Decoded, DecodedOp};
use crate::store::{self, Meta, Store};

pub(crate) const LOG_FILE: &str = "log.bin";
const MAGIC: &[u8; 8] = b"JSEXLOG\0";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 12;
const FRAME_HEADER_LEN: usize = 8;

pub(crate) fn import(dir: &Path, store: &Store) -> io::Result<Option<Meta>> {
    let path = dir.join(LOG_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if store::has_data(store)? {
        return Ok(None);
    }
    let records = decode(&bytes)?;
    let Some(meta) = replay(store, records)? else {
        return Ok(None);
    };
    Ok(Some(meta))
}

fn replay(store: &Store, records: Vec<Decoded>) -> io::Result<Option<Meta>> {
    let mut data = BTreeMap::new();
    let mut seq = 0;
    let mut cv = 0;
    for record in records {
        seq = record.seq;
        cv = record.cv;
        for op in record.ops {
            match op {
                DecodedOp::Put(key, value) => {
                    data.insert(key, value);
                }
                DecodedOp::Delete(key) => {
                    data.remove(&key);
                }
            }
        }
    }
    if seq == 0 {
        return Ok(None);
    }
    let bytes = data
        .iter()
        .map(|(key, value)| (key.len() + value.len()) as u64)
        .sum();
    store.write(|txn| store::install_legacy(txn, &data, seq, cv, seq, bytes))?;
    Ok(Some(Meta {
        seq,
        cv,
        floor: seq,
        bytes,
    }))
}

fn decode(data: &[u8]) -> io::Result<Vec<Decoded>> {
    if data.len() < HEADER_LEN {
        return Ok(Vec::new());
    }
    if &data[..MAGIC.len()] != MAGIC {
        return Err(invalid("bad legacy log magic"));
    }
    let version = u32::from_le_bytes(fixed(&data[MAGIC.len()..HEADER_LEN])?);
    if version != VERSION {
        return Err(invalid(&format!(
            "unsupported legacy log version {version}"
        )));
    }
    let mut out = Vec::new();
    let mut at = HEADER_LEN;
    while data.len().saturating_sub(at) >= FRAME_HEADER_LEN {
        let len = u32::from_le_bytes(fixed(&data[at..at + 4])?) as usize;
        let body_at = at + FRAME_HEADER_LEN;
        let Some(end) = body_at.checked_add(len).filter(|end| *end <= data.len()) else {
            break;
        };
        let crc = u32::from_le_bytes(fixed(&data[at + 4..body_at])?);
        let body = &data[body_at..end];
        if crc32(body) != crc {
            return Err(invalid("legacy log checksum mismatch"));
        }
        out.push(record::decode(body)?);
        at = end;
    }
    Ok(out)
}

fn fixed(bytes: &[u8]) -> io::Result<[u8; 4]> {
    bytes
        .try_into()
        .map_err(|_| invalid("truncated legacy log header"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-cells: {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("jsrex-legacy-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn framed(seq: u64, cv: u64, ops: &[(&[u8], Option<&[u8]>)]) -> Vec<u8> {
        let body = record::encode(seq, cv, ops.iter().copied()).unwrap();
        let mut out = Vec::new();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&crc32(&body).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn imports_once_and_keeps_the_last_value() {
        let dir = temp_dir("import");
        let mut log = Vec::new();
        log.extend_from_slice(MAGIC);
        log.extend_from_slice(&VERSION.to_le_bytes());
        log.extend_from_slice(&framed(1, 1, &[(b"route:a", Some(b"one"))]));
        log.extend_from_slice(&framed(
            2,
            2,
            &[(b"route:a", None), (b"route:b", Some(b"two"))],
        ));
        std::fs::write(dir.join(LOG_FILE), &log).unwrap();
        let store = Store::open(&dir.join(store::DB_FILE)).unwrap();
        let meta = import(&dir, &store).unwrap().unwrap();
        assert_eq!(meta.seq, 2);
        assert_eq!(meta.floor, 2);
        let rows = store.read(|txn| store::scan(txn, b"route:")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows.get(b"route:b".as_slice()).unwrap(), b"two");
        assert!(import(&dir, &store).unwrap().is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}
