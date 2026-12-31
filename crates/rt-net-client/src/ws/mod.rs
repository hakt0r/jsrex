//! The WebSocket client connection.

use std::io;

mod client;
mod client_io;
mod write;

pub use client::{WsClient, WsClientConfig};
pub use write::WsSender;

pub(crate) fn to_io(err: rt_net_common::ws::frame::WsError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err.to_string())
}
