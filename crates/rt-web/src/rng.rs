use std::io;

use rsa::rand_core::{TryCryptoRng, TryRng, UnwrapErr};

pub(crate) fn os_rng() -> UnwrapErr<OsRng> {
    UnwrapErr(OsRng)
}

pub(crate) fn fill_random(buf: &mut [u8]) -> io::Result<()> {
    let mut filled = 0;
    while filled < buf.len() {
        // SAFETY: `buf[filled..]` is a live slice; `getrandom(2)` writes at most
        // its length and returns the count or a negative errno.
        let n =
            // SAFETY: `buf[filled..]` is a live slice and `getrandom` writes at most its length.
            unsafe { libc::getrandom(buf[filled..].as_mut_ptr().cast(), buf.len() - filled, 0) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        filled += n as usize;
    }
    Ok(())
}

pub(crate) struct OsRng;

impl TryRng for OsRng {
    type Error = io::Error;

    fn try_next_u32(&mut self) -> io::Result<u32> {
        let mut bytes = [0u8; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_ne_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> io::Result<u64> {
        let mut bytes = [0u8; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_ne_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> io::Result<()> {
        fill_random(dst)
    }
}

impl TryCryptoRng for OsRng {}
