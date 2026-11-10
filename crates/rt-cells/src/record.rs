use std::io;

pub const MAX_KEY_LEN: usize = 1 << 20;
pub const MAX_VALUE_LEN: usize = 64 << 20;
pub(crate) const MAX_PENDING_OPS: usize = 1 << 16;
const MAX_OPS: usize = 1 << 20;
pub(crate) const MAX_RECORD_LEN: usize = 256 << 20;

const PUT: u8 = 1;
const DELETE: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DecodedOp {
    Put(Vec<u8>, Vec<u8>),
    Delete(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub seq: u64,
    pub cv: u64,
    pub ops: Vec<DecodedOp>,
}

pub(crate) fn encode<'a>(
    seq: u64,
    cv: u64,
    ops: impl Iterator<Item = (&'a [u8], Option<&'a [u8]>)>,
) -> io::Result<Vec<u8>> {
    let ops: Vec<(&[u8], Option<&[u8]>)> = ops.collect();
    let count = u32::try_from(ops.len()).map_err(|_| invalid("too many ops"))?;
    let mut body = Vec::new();
    body.extend_from_slice(&seq.to_le_bytes());
    body.extend_from_slice(&cv.to_le_bytes());
    body.extend_from_slice(&count.to_le_bytes());
    for (key, value) in ops {
        encode_op(&mut body, key, value)?;
    }
    if body.len() > MAX_RECORD_LEN {
        return Err(invalid("record too large"));
    }
    Ok(body)
}

pub(crate) fn encode_decoded(record: &Decoded) -> io::Result<Vec<u8>> {
    encode(record.seq, record.cv, record.ops.iter().map(op_pair))
}

fn op_pair(op: &DecodedOp) -> (&[u8], Option<&[u8]>) {
    match op {
        DecodedOp::Put(key, value) => (key, Some(value)),
        DecodedOp::Delete(key) => (key, None),
    }
}

pub(crate) fn decode(body: &[u8]) -> io::Result<Decoded> {
    let mut reader = Reader::new(body);
    let seq = reader.u64()?;
    let cv = reader.u64()?;
    let count = reader.u32()? as usize;
    if count > MAX_OPS {
        return Err(invalid("too many ops"));
    }
    let mut ops = Vec::with_capacity(count);
    for _ in 0..count {
        ops.push(reader.op()?);
    }
    if !reader.done() {
        return Err(invalid("trailing bytes"));
    }
    Ok(Decoded { seq, cv, ops })
}

fn encode_op(out: &mut Vec<u8>, key: &[u8], value: Option<&[u8]>) -> io::Result<()> {
    check_len(key.len(), MAX_KEY_LEN, "key")?;
    match value {
        Some(value) => {
            check_len(value.len(), MAX_VALUE_LEN, "value")?;
            out.push(PUT);
            write_u64(out, key.len())?;
            out.extend_from_slice(key);
            write_u64(out, value.len())?;
            out.extend_from_slice(value);
        }
        None => {
            out.push(DELETE);
            write_u64(out, key.len())?;
            out.extend_from_slice(key);
        }
    }
    Ok(())
}

fn write_u64(out: &mut Vec<u8>, value: usize) -> io::Result<()> {
    let value = u64::try_from(value).map_err(|_| invalid("length overflow"))?;
    out.extend_from_slice(&value.to_le_bytes());
    Ok(())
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
            return Err(invalid("truncated record"));
        }
        let slice = &self.data[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> io::Result<u32> {
        let bytes = self.take(4)?;
        let mut buf = [0u8; 4];
        buf.copy_from_slice(bytes);
        Ok(u32::from_le_bytes(buf))
    }

    fn u64(&mut self) -> io::Result<u64> {
        let bytes = self.take(8)?;
        let mut buf = [0u8; 8];
        buf.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(buf))
    }

    fn len(&mut self, max: usize, what: &str) -> io::Result<usize> {
        let value = usize::try_from(self.u64()?).map_err(|_| invalid("length overflow"))?;
        check_len(value, max, what)?;
        Ok(value)
    }

    fn op(&mut self) -> io::Result<DecodedOp> {
        match self.u8()? {
            PUT => {
                let key_len = self.len(MAX_KEY_LEN, "key")?;
                let key = self.take(key_len)?.to_vec();
                let value_len = self.len(MAX_VALUE_LEN, "value")?;
                let value = self.take(value_len)?.to_vec();
                Ok(DecodedOp::Put(key, value))
            }
            DELETE => {
                let key_len = self.len(MAX_KEY_LEN, "key")?;
                let key = self.take(key_len)?.to_vec();
                Ok(DecodedOp::Delete(key))
            }
            _ => Err(invalid("unknown op")),
        }
    }
}
