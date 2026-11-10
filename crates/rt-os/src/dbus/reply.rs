//! D-Bus reply/signal framing and the little demarshalling `rt:desktop` needs.
//!
//! A message is a 16-byte fixed header, an `a(yv)` header-field array, padding
//! to 8, then the body. Only the fields a reply carries are read: the message
//! type, the reply serial to match against, an optional error name, and the
//! body signature used to pull a string out of an error.

use std::io::{self, Read};
use std::os::unix::net::UnixStream;

use super::reader::Reader;
use super::{malformed, truncated};

const FIXED: usize = 16;
const LITTLE_ENDIAN: u8 = b'l';
const DEFAULT_ERROR: &str = "org.freedesktop.DBus.Error.Failed";

pub struct Message {
    pub message_type: u8,
    pub reply_serial: Option<u32>,
    pub signature: String,
    pub body: Vec<u8>,
    error_name: Option<String>,
}

pub fn read(stream: &mut UnixStream) -> io::Result<Message> {
    let fixed = fixed_header(stream)?;
    if fixed[0] != LITTLE_ENDIAN {
        return Err(malformed());
    }
    let body_length = length(&fixed[4..8])?;
    let fields_length = length(&fixed[12..16])?;
    let rest = read_rest(stream, fields_length, body_length)?;
    let body_start = fields_length.div_ceil(8) * 8;
    let header = parse_fields(&rest[..fields_length])?;
    Ok(Message {
        message_type: fixed[1],
        reply_serial: header.reply_serial,
        error_name: header.error_name,
        signature: header.signature,
        body: rest[body_start..body_start + body_length].to_vec(),
    })
}

impl Message {
    /// Turn a D-Bus error reply into an `io::Error` carrying its name and text.
    pub fn to_error(&self) -> io::Error {
        let name = self.error_name.as_deref().unwrap_or(DEFAULT_ERROR);
        let text = self.first_string().unwrap_or_default();
        io::Error::other(format!("rt:desktop: dbus: {name}: {text}"))
    }

    /// The first body argument, when the body is a bare string.
    pub fn first_string(&self) -> Option<String> {
        if !self.signature.starts_with('s') {
            return None;
        }
        Reader::new(&self.body).string().ok()
    }
}

#[derive(Default)]
struct Header {
    reply_serial: Option<u32>,
    error_name: Option<String>,
    signature: String,
}

fn parse_fields(bytes: &[u8]) -> io::Result<Header> {
    let mut reader = Reader::new(bytes);
    let mut header = Header::default();
    while !reader.done() {
        reader.align(8)?;
        let code = reader.u8()?;
        reader.signature()?;
        read_field(&mut reader, code, &mut header)?;
    }
    Ok(header)
}

fn read_field(reader: &mut Reader, code: u8, header: &mut Header) -> io::Result<()> {
    match code {
        1 | 2 | 3 | 6 | 7 => {
            reader.string()?;
        }
        4 => header.error_name = Some(reader.string()?),
        5 => header.reply_serial = Some(reader.u32()?),
        8 => header.signature = reader.signature()?,
        9 => {
            reader.u32()?;
        }
        _ => return Err(malformed()),
    }
    Ok(())
}

fn fixed_header(stream: &mut UnixStream) -> io::Result<[u8; FIXED]> {
    let mut fixed = [0u8; FIXED];
    stream.read_exact(&mut fixed)?;
    Ok(fixed)
}

fn read_rest(stream: &mut UnixStream, fields: usize, body: usize) -> io::Result<Vec<u8>> {
    let padding = fields.div_ceil(8) * 8 - fields;
    let mut rest = vec![0u8; fields + padding + body];
    stream.read_exact(&mut rest)?;
    Ok(rest)
}

fn length(bytes: &[u8]) -> io::Result<usize> {
    bytes
        .try_into()
        .map(u32::from_le_bytes)
        .map(|value| value as usize)
        .map_err(|_| truncated())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(message_type: u8, reply_serial: u32, error: Option<&str>, body: &[u8]) -> Vec<u8> {
        let mut fields = Vec::new();
        field(&mut fields, 5, "u", &reply_serial.to_le_bytes());
        if let Some(name) = error {
            field(&mut fields, 4, "s", name.as_bytes());
        }
        let mut out = Vec::new();
        out.extend([b'l', message_type, 0, 1]);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(3u32.to_le_bytes());
        out.extend((fields.len() as u32).to_le_bytes());
        out.extend_from_slice(&fields);
        out.resize(out.len() + (8 - out.len() % 8) % 8, 0);
        out.extend_from_slice(body);
        out
    }

    fn field(out: &mut Vec<u8>, code: u8, kind: &str, value: &[u8]) {
        out.resize(out.len() + (8 - out.len() % 8) % 8, 0);
        out.push(code);
        out.push(kind.len() as u8);
        out.extend_from_slice(kind.as_bytes());
        out.push(0);
        if kind == "s" {
            out.resize(out.len() + (4 - out.len() % 4) % 4, 0);
            out.extend((value.len() as u32).to_le_bytes());
            out.extend_from_slice(value);
            out.push(0);
        } else {
            out.extend_from_slice(value);
        }
    }

    #[test]
    fn a_return_reply_is_demarshalled() {
        let bytes = frame(2, 7, None, &[2, 0, 0, 0, b'o', b'k', 0]);
        let mut stream = UnixStream::pair().expect("pair");
        std::io::Write::write_all(&mut stream.0, &bytes).expect("write");
        let mut message = read(&mut stream.1).expect("read");
        assert_eq!(message.message_type, 2);
        assert_eq!(message.reply_serial, Some(7));
        message.signature = "s".to_string();
        assert_eq!(message.first_string().as_deref(), Some("ok"));
    }

    #[test]
    fn an_error_reply_carries_its_name_and_text() {
        let name = "org.freedesktop.DBus.Error.ServiceUnknown";
        let text = b"no such service";
        let mut body = Vec::new();
        body.extend((text.len() as u32).to_le_bytes());
        body.extend_from_slice(text);
        body.push(0);
        let bytes = frame(3, 9, Some(name), &body);
        let mut stream = UnixStream::pair().expect("pair");
        std::io::Write::write_all(&mut stream.0, &bytes).expect("write");
        let mut message = read(&mut stream.1).expect("read");
        message.signature = "s".to_string();
        let error = message.to_error().to_string();
        assert!(error.contains(name), "{error}");
        assert!(error.contains("no such service"), "{error}");
    }
}
