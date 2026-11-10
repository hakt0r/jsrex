//! The SASL handshake a D-Bus client performs before sending messages.
//!
//! The exchange is line-based: a leading NUL, then `AUTH EXTERNAL` carrying the
//! process uid (as a hex-encoded ASCII decimal) — the mechanism the session bus
//! accepts for a same-uid peer — then `BEGIN` once the server answers `OK`.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;

const NUL: u8 = 0;
const BEGIN: &[u8] = b"BEGIN\r\n";

pub fn authenticate(stream: &mut UnixStream) -> io::Result<()> {
    stream.write_all(&[NUL])?;
    stream.write_all(auth_line().as_bytes())?;
    let reply = read_line(stream)?;
    if !reply.starts_with("OK") {
        return Err(rejected(&reply));
    }
    stream.write_all(BEGIN)
}

fn auth_line() -> String {
    format!("AUTH EXTERNAL {}\r\n", hex_uid())
}

fn hex_uid() -> String {
    let uid = uid().to_string();
    let mut out = String::with_capacity(uid.len() * 2);
    for byte in uid.bytes() {
        out.push(hex(byte >> 4));
        out.push(hex(byte & 0x0f));
    }
    out
}

fn uid() -> u32 {
    // SAFETY: `getuid` reads the caller's uid, cannot fail, and touches no memory.
    unsafe { libc::getuid() }
}

fn hex(nibble: u8) -> char {
    char::from(b"0123456789abcdef"[usize::from(nibble & 0x0f)])
}

fn read_line(stream: &mut UnixStream) -> io::Result<String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while stream.read(&mut byte)? == 1 {
        line.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&line).trim().to_string())
}

fn rejected(reply: &str) -> io::Error {
    io::Error::other(format!(
        "rt:desktop: dbus: authentication rejected: {reply}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uid_is_hex_encoded_ascii() {
        assert_eq!(hex_uid(), hex_encode(&uid().to_string()));
    }

    fn hex_encode(text: &str) -> String {
        let mut out = String::new();
        for byte in text.bytes() {
            out.push(hex(byte >> 4));
            out.push(hex(byte & 0x0f));
        }
        out
    }

    #[test]
    fn the_auth_line_names_the_external_mechanism() {
        assert!(auth_line().starts_with("AUTH EXTERNAL "));
        assert!(auth_line().ends_with("\r\n"));
    }
}
