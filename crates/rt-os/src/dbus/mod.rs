//! A minimal, dependency-free D-Bus client — just enough for `rt:desktop`.
//!
//! The desktop surface makes three one-shot, blocking session-bus method calls
//! (`OpenURI`, portal `AddNotification`, freedesktop `Notify`). `zbus` dragged
//! in an async executor and 67 crates for that; `rustbus`, the shallowest
//! alternative, still cost 16. This module speaks the wire protocol directly
//! over a plain [`UnixStream`], using only `std` and the crate's frozen `libc`.
//!
//! Shape, in the order a call happens:
//!
//! ```text
//!   address::connect_session  ─▶ UnixStream
//!   auth::authenticate        ─▶ SASL EXTERNAL + BEGIN
//!   hello                     ─▶ org.freedesktop.DBus.Hello
//!   call(call)                ─▶ codec::method_call ─▶ write ─▶ await_reply
//! ```
//!
//! Only what the portals use is implemented: fixed header fields, `a{sv}`
//! variant dicts, and string/object-path/signature/uint32/int32 values. The
//! desktop path is not the hot path, so a blocking stream is the right trade.

use std::io::{self, Write};
use std::os::unix::net::UnixStream;

mod address;
mod auth;
mod codec;
mod reader;
mod reply;
mod value;

pub use codec::{Arg, Call};
pub use reply::Message;
pub use value::Value;

const BUS_DESTINATION: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const BUS_INTERFACE: &str = "org.freedesktop.DBus";
const HELLO: &str = "Hello";

const METHOD_RETURN: u8 = 2;
const METHOD_ERROR: u8 = 3;

/// A blocking session-bus connection. `open`/`notify` are rare and
/// user-initiated, so each call pays the connect cost rather than caching a
/// connection; a machine with no session bus simply fails to connect.
pub struct Connection {
    stream: UnixStream,
    serial: u32,
}

impl Connection {
    /// Connect to `$DBUS_SESSION_BUS_ADDRESS`, authenticate, and say `Hello`.
    pub fn session() -> io::Result<Self> {
        let stream = address::connect_session()?;
        let mut connection = Connection { stream, serial: 0 };
        auth::authenticate(&mut connection.stream)?;
        connection.hello()?;
        Ok(connection)
    }

    /// Connect to the system bus, authenticate, and say `Hello`.
    pub fn system() -> io::Result<Self> {
        let stream = address::connect_system()?;
        let mut connection = Connection { stream, serial: 0 };
        auth::authenticate(&mut connection.stream)?;
        connection.hello()?;
        Ok(connection)
    }

    /// Send a method call and return its decoded body values.
    ///
    /// A D-Bus error reply becomes an `Err`; signals interleaved with the reply
    /// are skipped.
    pub fn call_values(&mut self, call: &Call) -> io::Result<Vec<Value>> {
        let serial = self.next_serial();
        let message = codec::method_call(serial, call);
        self.stream.write_all(&message)?;
        loop {
            let reply = reply::read(&mut self.stream)?;
            if reply.reply_serial != Some(serial) {
                continue;
            }
            match reply.message_type {
                METHOD_RETURN => return value::decode(&reply.signature, &reply.body),
                METHOD_ERROR => return Err(reply.to_error()),
                _ => continue,
            }
        }
    }

    /// Send a method call and block until its reply arrives, skipping any
    /// interleaved signals. A D-Bus error reply becomes an `Err`.
    pub fn call(&mut self, call: &Call) -> io::Result<()> {
        let serial = self.next_serial();
        let message = codec::method_call(serial, call);
        self.stream.write_all(&message)?;
        self.await_reply(serial)
    }

    fn hello(&mut self) -> io::Result<()> {
        let call = Call {
            destination: BUS_DESTINATION,
            path: BUS_PATH,
            interface: BUS_INTERFACE,
            member: HELLO,
            args: &[],
        };
        self.call(&call)
    }

    fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    fn await_reply(&mut self, serial: u32) -> io::Result<()> {
        loop {
            let message = reply::read(&mut self.stream)?;
            if message.reply_serial != Some(serial) {
                continue;
            }
            match message.message_type {
                METHOD_RETURN => return Ok(()),
                METHOD_ERROR => return Err(message.to_error()),
                _ => continue,
            }
        }
    }
}

pub(crate) fn malformed() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "rt:desktop: dbus: malformed message",
    )
}

pub(crate) fn truncated() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "rt:desktop: dbus: truncated message",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serials_start_at_one_and_wrap_past_zero() {
        let mut connection = Connection {
            stream: UnixStream::pair().expect("pair").0,
            serial: 0,
        };
        assert_eq!(connection.next_serial(), 1);
        connection.serial = u32::MAX;
        assert_eq!(connection.next_serial(), 1);
    }
}
