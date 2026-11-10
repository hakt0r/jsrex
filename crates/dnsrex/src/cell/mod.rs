mod publish;
mod sync;

use std::io;
use std::path::Path;

use rt_cells::{Cell, CellId, OpenOptions};

use crate::zone::Db;

pub const KEY: &[u8] = b"zones";
pub const HEADER: &[u8] = b"DNSREX1\n";

pub use publish::{publish, publish_cell, publish_valid, Publish};
pub use sync::{spawn, SyncConfig};

pub fn open(state: &Path, class: &str, id: &str) -> io::Result<Cell> {
    rt_cells::open(CellId::new(class, id), OpenOptions::at(state))
}

pub fn load(bytes: &[u8]) -> io::Result<Db> {
    let body = bytes
        .strip_prefix(HEADER)
        .ok_or_else(|| invalid("cell value is not a dnsrex zone blob"))?;
    let text = std::str::from_utf8(body)
        .map_err(|_| invalid("dnsrex zone blob is not UTF-8"))?;
    crate::zone::parse(text).map_err(|error| invalid(error.to_string()))
}

pub fn blob(data: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER.len() + data.len());
    out.extend_from_slice(HEADER);
    out.extend_from_slice(data.as_bytes());
    out
}

pub fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
