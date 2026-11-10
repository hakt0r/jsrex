//! HTTP/2 flow-control windows (RFC 9113 §5.2). A window is a signed counter
//! because a peer may over-decrement before a `WINDOW_UPDATE` lands; negative
//! means "blocked" and `available` reports zero.

use std::io;

pub struct Window {
    size: i64,
}

impl Window {
    pub fn new(size: i64) -> Self {
        Self { size }
    }

    pub fn available(&self) -> usize {
        self.size.max(0) as usize
    }

    pub fn spend(&mut self, n: usize) {
        self.size -= n as i64;
    }

    pub fn add(&mut self, n: u32) -> io::Result<()> {
        let next = self.size + i64::from(n);
        if next > 0x7fff_ffff {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rt-http h2: flow-control window overflow",
            ));
        }
        self.size = next;
        Ok(())
    }

    /// Shift the window by `delta` (a peer's `INITIAL_WINDOW_SIZE` change).
    pub fn shift(&mut self, delta: i64) {
        self.size += delta;
        if self.size < 0 {
            self.size = 0;
        }
    }
}
