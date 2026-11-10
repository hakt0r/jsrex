//! Replication segment wire format: `magic[8] = "JSEXSEG\0"`, `version u32 = 2`,
//! `from_seq u64`, `seq u64`, `cv u64`, `epoch u64`, `count u32`, then the same
//! framed records as the log (`len u32 | crc32 u32 | body[len]`). A contiguous
//! segment carries every committed record after `from_seq`, including the
//! reserved lease record, so a peer can replay user ops and leases in order.
//! The header epoch is the sender's lease epoch at export time: a peer with a
//! higher epoch must reject the whole segment even when it carries no lease
//! record of its own. Every record is checksum-validated before it is applied.

use std::io;

use crate::crc::crc32;
use crate::record::{self, Decoded, MAX_RECORD_LEN};

const MAGIC: &[u8; 8] = b"JSEXSEG\0";
const VERSION: u32 = 2;
pub(crate) const HEADER_LEN: usize = MAGIC.len() + 4 + 8 + 8 + 8 + 8 + 4;
const FRAME_HEADER_LEN: usize = 8;
const MAX_RECORDS: usize = 1 << 20;
const MAX_SEGMENT_LEN: usize = 512 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    from_seq: u64,
    seq: u64,
    cv: u64,
    epoch: u64,
    snapshot_required: bool,
    records: Vec<Decoded>,
}

impl Segment {
    pub(crate) fn new(
        from_seq: u64,
        seq: u64,
        cv: u64,
        epoch: u64,
        snapshot_required: bool,
        records: Vec<Decoded>,
    ) -> Self {
        Self {
            from_seq,
            seq,
            cv,
            epoch,
            snapshot_required,
            records,
        }
    }

    pub fn snapshot_required(&self) -> bool {
        self.snapshot_required
    }

    pub fn from_seq(&self) -> u64 {
        self.from_seq
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn cv(&self) -> u64 {
        self.cv
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub(crate) fn records(&self) -> &[Decoded] {
        &self.records
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let count = u32::try_from(self.records.len()).map_err(|_| invalid("too many records"))?;
        let mut out = Vec::with_capacity(HEADER_LEN);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.from_seq.to_le_bytes());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.cv.to_le_bytes());
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        for record in &self.records {
            encode_frame(&mut out, record)?;
        }
        if out.len() > MAX_SEGMENT_LEN {
            return Err(invalid("segment too large"));
        }
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() < HEADER_LEN {
            return Err(invalid("truncated segment header"));
        }
        if &bytes[..MAGIC.len()] != MAGIC {
            return Err(invalid("bad segment magic"));
        }
        let version = u32::from_le_bytes(read_array(bytes, MAGIC.len())?);
        if version != VERSION {
            return Err(invalid(&format!(
                "unsupported segment format version {version} (supported: {VERSION})"
            )));
        }
        let from_seq = u64::from_le_bytes(read_array(bytes, 12)?);
        let seq = u64::from_le_bytes(read_array(bytes, 20)?);
        let cv = u64::from_le_bytes(read_array(bytes, 28)?);
        let epoch = u64::from_le_bytes(read_array(bytes, 36)?);
        let count = u32::from_le_bytes(read_array(bytes, 44)?) as usize;
        if count > MAX_RECORDS {
            return Err(invalid("too many records"));
        }
        let records = decode_records(bytes, count)?;
        Ok(Self {
            from_seq,
            seq,
            cv,
            epoch,
            snapshot_required: false,
            records,
        })
    }
}

fn encode_frame(out: &mut Vec<u8>, record: &Decoded) -> io::Result<()> {
    let body = record::encode_decoded(record)?;
    let len = u32::try_from(body.len()).map_err(|_| invalid("record too large"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&crc32(&body).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(())
}

fn decode_records(bytes: &[u8], count: usize) -> io::Result<Vec<Decoded>> {
    let mut at = HEADER_LEN;
    let mut records = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let len = frame_len(bytes, at)?;
        let crc = u32::from_le_bytes(read_array(bytes, at + 4)?);
        let body_at = at + FRAME_HEADER_LEN;
        let end = body_at
            .checked_add(len)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| invalid("truncated segment record"))?;
        let body = &bytes[body_at..end];
        if crc32(body) != crc {
            return Err(invalid("segment record checksum mismatch"));
        }
        records.push(record::decode(body)?);
        at = end;
    }
    if at != bytes.len() {
        return Err(invalid("trailing segment bytes"));
    }
    Ok(records)
}

fn frame_len(bytes: &[u8], at: usize) -> io::Result<usize> {
    let end = at
        .checked_add(4)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| invalid("truncated segment record"))?;
    let len = u32::from_le_bytes(read_array(bytes, at)?) as usize;
    if len > MAX_RECORD_LEN || end.checked_add(4 + len).is_none() {
        return Err(invalid("corrupt segment record length"));
    }
    Ok(len)
}

fn read_array<const N: usize>(bytes: &[u8], at: usize) -> io::Result<[u8; N]> {
    let end = at
        .checked_add(N)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| invalid("truncated segment header"))?;
    bytes[at..end]
        .try_into()
        .map_err(|_| invalid("truncated segment header"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-cells: {message}"))
}
