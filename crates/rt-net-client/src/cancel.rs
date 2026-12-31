use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Sticky cancellation for one socket's in-flight receive.
///
/// `cancel()` records the intent and returns the armed ring op, so the caller
/// can submit `Op::Cancel`. Once cancelled, no new read is submitted; this is
/// what makes a `recv` racing `close` resolve instead of parking forever.
#[derive(Default)]
pub struct CancelToken {
    cancelled: AtomicBool,
    inflight: AtomicU64,
}

impl CancelToken {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn cancel(&self) -> Option<u64> {
        self.cancelled.store(true, Ordering::SeqCst);
        self.interrupt()
    }

    /// Cancel the currently armed op without marking the socket dead, so an
    /// interrupted receive can re-arm later.
    pub fn interrupt(&self) -> Option<u64> {
        match self.inflight.load(Ordering::SeqCst) {
            0 => None,
            op => Some(op),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn track(&self, op: Option<u64>) {
        self.inflight.store(op.unwrap_or(0), Ordering::SeqCst);
    }
}
