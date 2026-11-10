use crate::cells::CellId;

/// A `(cell, version)` pair — the only thing that crosses the boundary per
/// update. The payload is fetched separately, and only when the version moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Update {
    pub cell: CellId,
    pub version: u64,
}

/// Per-thread buffer of pending cell updates.
///
/// Native sources push here without ever calling into JS. `op_sig_drain` drains
/// the whole thing in one call.
#[derive(Debug, Default)]
pub struct UpdateBuffer {
    pending: Vec<Update>,
}

impl UpdateBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, update: Update) {
        self.pending.push(update);
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Take everything queued, leaving the buffer empty. One call, one batch.
    pub fn drain(&mut self) -> Vec<Update> {
        std::mem::take(&mut self.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_is_all_or_nothing() {
        let mut buf = UpdateBuffer::new();
        buf.push(Update {
            cell: 1,
            version: 1,
        });
        buf.push(Update {
            cell: 2,
            version: 1,
        });
        assert_eq!(buf.len(), 2);

        let drained = buf.drain();
        assert_eq!(drained.len(), 2, "one drain yields the whole batch");
        assert!(buf.is_empty(), "buffer is empty after a single drain");
        assert!(buf.drain().is_empty(), "a second drain yields nothing");
    }
}
