use std::io;

mod asymmetric;
mod compression;
mod hash;
mod html;
mod image;
mod plugin;
mod rng;
mod rsa;
mod symmetric;

pub(crate) fn failed(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("jsrex: {message}"))
}
