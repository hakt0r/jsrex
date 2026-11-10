use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_PAYLOAD: usize = 128 << 20;
pub const HEADER_LEN: usize = 12;
const VERSION: u8 = 1;
const MAGIC: [u8; 4] = *b"DNSX";

pub const UNAUTHORIZED: u16 = 1;
pub const MALFORMED: u16 = 2;
pub const GAP: u16 = 3;
pub const APPLY_FAILED: u16 = 4;
pub const PUBLISH_FAILED: u16 = 5;
pub const UNSUPPORTED: u16 = 6;
pub const CONFLICT: u16 = 7;
pub const INVALID: u16 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hello = 1,
    StatusReq = 2,
    StatusRep = 3,
    Segment = 4,
    Snapshot = 5,
    Publish = 6,
    Ack = 7,
    Error = 8,
    ZoneReq = 9,
    ZoneRep = 10,
    ExportReq = 11,
    ExportRep = 12,
}

impl Kind {
    fn from_byte(byte: u8) -> io::Result<Self> {
        match byte {
            1 => Ok(Self::Hello),
            2 => Ok(Self::StatusReq),
            3 => Ok(Self::StatusRep),
            4 => Ok(Self::Segment),
            5 => Ok(Self::Snapshot),
            6 => Ok(Self::Publish),
            7 => Ok(Self::Ack),
            8 => Ok(Self::Error),
            9 => Ok(Self::ZoneReq),
            10 => Ok(Self::ZoneRep),
            11 => Ok(Self::ExportReq),
            12 => Ok(Self::ExportRep),
            _ => Err(malformed("unknown frame kind")),
        }
    }

    fn to_byte(self) -> u8 {
        self as u8
    }
}

#[derive(Debug)]
pub struct Frame {
    pub kind: Kind,
    pub payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub seq: u64,
    pub cv: u64,
    pub serving_seq: u64,
}

impl Status {
    pub fn encode(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(24);
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.cv.to_le_bytes());
        out.extend_from_slice(&self.serving_seq.to_le_bytes());
        out
    }

    pub fn decode(payload: &[u8]) -> io::Result<Self> {
        Ok(Self {
            seq: u64_at(payload, 0)?,
            cv: u64_at(payload, 8)?,
            serving_seq: u64_at(payload, 16)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ack {
    pub seq: u64,
    pub cv: u64,
    pub applied: u64,
    pub epoch: u64,
}

impl Ack {
    pub fn encode(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32);
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.cv.to_le_bytes());
        out.extend_from_slice(&self.applied.to_le_bytes());
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out
    }

    pub fn decode(payload: &[u8]) -> io::Result<Self> {
        Ok(Self {
            seq: u64_at(payload, 0)?,
            cv: u64_at(payload, 8)?,
            applied: u64_at(payload, 16)?,
            epoch: u64_at(payload, 24)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub seq: u64,
    pub cv: u64,
    pub text: String,
}

impl Zone {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let length =
            u32::try_from(self.text.len()).map_err(|_| malformed("zone text too long"))?;
        let mut out = Vec::with_capacity(20 + self.text.len());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.cv.to_le_bytes());
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(self.text.as_bytes());
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> io::Result<Self> {
        let seq = u64_at(payload, 0)?;
        let cv = u64_at(payload, 8)?;
        let length = payload
            .get(16..20)
            .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
            .ok_or_else(truncated)?;
        let text = payload.get(20..20 + length).ok_or_else(truncated)?;
        let text = std::str::from_utf8(text).map_err(|_| malformed("zone text is not UTF-8"))?;
        Ok(Self {
            seq,
            cv,
            text: text.to_string(),
        })
    }
}

pub fn error_payload(code: u16, message: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + message.len());
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(message.as_bytes());
    out
}

pub fn decode_error(payload: &[u8]) -> (u16, String) {
    let code = payload
        .get(..2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        .unwrap_or(0);
    let message = String::from_utf8_lossy(payload.get(2..).unwrap_or_default()).into_owned();
    (code, message)
}

pub fn publish_payload(if_seq: u64, owner: &str, data: &str) -> io::Result<Vec<u8>> {
    let owner = owner.as_bytes();
    let owner_len =
        u16::try_from(owner.len()).map_err(|_| malformed("publish owner is too long"))?;
    let mut out = Vec::with_capacity(10 + owner.len() + data.len());
    out.extend_from_slice(&if_seq.to_le_bytes());
    out.extend_from_slice(&owner_len.to_le_bytes());
    out.extend_from_slice(owner);
    out.extend_from_slice(data.as_bytes());
    Ok(out)
}

pub fn parse_publish(payload: &[u8]) -> io::Result<(u64, &str, &str)> {
    let if_seq = u64_at(payload, 0)?;
    let length = payload.get(8..10).ok_or_else(truncated)?;
    let owner_len = u16::from_le_bytes([length[0], length[1]]) as usize;
    let owner = payload.get(10..10 + owner_len).ok_or_else(truncated)?;
    let data = payload.get(10 + owner_len..).ok_or_else(truncated)?;
    let owner = std::str::from_utf8(owner).map_err(|_| malformed("publish owner is not UTF-8"))?;
    let data = std::str::from_utf8(data).map_err(|_| malformed("publish data is not UTF-8"))?;
    Ok((if_seq, owner, data))
}

pub fn export_req(from: u64) -> Vec<u8> {
    from.to_le_bytes().to_vec()
}

pub fn parse_export_req(payload: &[u8]) -> io::Result<u64> {
    u64_at(payload, 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    pub seq: u64,
    pub cv: u64,
    pub snapshot: bool,
    pub bytes: Vec<u8>,
}

impl Export {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let length = u32::try_from(self.bytes.len()).map_err(|_| malformed("export too long"))?;
        let mut out = Vec::with_capacity(21 + self.bytes.len());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.cv.to_le_bytes());
        out.push(self.snapshot as u8);
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&self.bytes);
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> io::Result<Self> {
        let seq = u64_at(payload, 0)?;
        let cv = u64_at(payload, 8)?;
        let snapshot = *payload.get(16).ok_or_else(truncated)? != 0;
        let length = payload.get(17..21).ok_or_else(truncated)?;
        let length = u32::from_le_bytes([length[0], length[1], length[2], length[3]]) as usize;
        let bytes = payload.get(21..21 + length).ok_or_else(truncated)?.to_vec();
        Ok(Self {
            seq,
            cv,
            snapshot,
            bytes,
        })
    }
}

pub fn encode(kind: Kind, payload: &[u8]) -> io::Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD {
        return Err(too_large());
    }
    let length = payload.len() as u32;
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.push(VERSION);
    out.push(kind.to_byte());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

pub fn decode(bytes: &[u8]) -> io::Result<Frame> {
    let (kind, length) = parse_header(bytes)?;
    let payload = bytes
        .get(HEADER_LEN..HEADER_LEN + length)
        .ok_or_else(truncated)?;
    Ok(Frame {
        kind,
        payload: payload.to_vec(),
    })
}

pub async fn read_frame<R>(reader: &mut R) -> io::Result<Frame>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; HEADER_LEN];
    reader.read_exact(&mut header).await?;
    let (kind, length) = parse_header(&header)?;
    let mut payload = vec![0u8; length];
    reader.read_exact(&mut payload).await?;
    Ok(Frame { kind, payload })
}

pub async fn write_frame<W>(writer: &mut W, kind: Kind, payload: &[u8]) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    let bytes = encode(kind, payload)?;
    writer.write_all(&bytes).await?;
    writer.flush().await
}

fn parse_header(header: &[u8]) -> io::Result<(Kind, usize)> {
    if header.len() < HEADER_LEN {
        return Err(truncated());
    }
    if header[..4] != MAGIC {
        return Err(malformed("bad frame magic"));
    }
    if header[4] != VERSION {
        return Err(malformed("unsupported frame version"));
    }
    let kind = Kind::from_byte(header[5])?;
    let length = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    if length > MAX_PAYLOAD {
        return Err(too_large());
    }
    Ok((kind, length))
}

fn u64_at(payload: &[u8], at: usize) -> io::Result<u64> {
    let bytes = payload.get(at..at + 8).ok_or_else(truncated)?;
    let mut value = [0u8; 8];
    value.copy_from_slice(bytes);
    Ok(u64::from_le_bytes(value))
}

fn malformed(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn truncated() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "truncated frame")
}

fn too_large() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "frame payload too large")
}
