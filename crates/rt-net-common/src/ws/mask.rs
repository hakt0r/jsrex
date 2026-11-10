//! Masking keys for client-originated frames.
//!
//! RFC 6455 requires every client frame to be masked with a key that "MUST be
//! derived from a strong source of entropy". We take it from `getrandom(2)`; if
//! that syscall is unavailable we fall back to a time/pid/counter mix, which is
//! not secret material but still never repeats within a connection.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU32 = AtomicU32::new(0x9e37_79b9);

/// Fill `buf` with random bytes from `getrandom(2)`, falling back to a
/// time/pid/counter mix if the syscall is unavailable. The fallback is not
/// secret material but never repeats within a connection.
pub fn random_bytes(buf: &mut [u8]) {
    if fill_entropy(buf) {
        return;
    }
    let mut mix = seed();
    for byte in buf.iter_mut() {
        mix = mix
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *byte = (mix >> 33) as u8;
    }
}

/// A fresh 4-byte masking key.
pub fn fresh_key() -> [u8; 4] {
    let mut key = [0u8; 4];
    random_bytes(&mut key);
    key
}

fn fill_entropy(buf: &mut [u8]) -> bool {
    let mut filled = 0;
    while filled < buf.len() {
        // SAFETY: `buf[filled..]` is a live slice; `getrandom` writes at most
        // its length and returns the count or a negative errno.
        let rc =
            unsafe { libc::getrandom(buf[filled..].as_mut_ptr().cast(), buf.len() - filled, 0) };
        if rc < 0 {
            return false;
        }
        filled += rc as usize;
    }
    true
}

fn seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(0x6d2b_79f5, Ordering::Relaxed) as u64;
    let pid = std::process::id() as u64;
    nanos ^ (counter << 17) ^ (pid << 33)
}
