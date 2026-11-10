//! Release guards for receive-arena refs held across await points.
//!
//! An error return drops a plain `BufRef`, which does not return its slot to the
//! provided-buffer ring. These guards release whatever they still own on every
//! exit path; a successful hand-off disarms them with `take`.

use std::collections::VecDeque;

use rt_ring::{BufRef, Reactor};

use super::stream::Chunk;

/// A queue of arena refs that releases what it still holds when dropped.
pub(super) struct Refs<'a> {
    reactor: &'a Reactor,
    bufs: VecDeque<BufRef>,
    armed: bool,
}

impl<'a> Refs<'a> {
    pub(super) fn new(reactor: &'a Reactor) -> Self {
        Self {
            reactor,
            bufs: VecDeque::new(),
            armed: true,
        }
    }

    pub(super) fn extend(&mut self, bufs: impl IntoIterator<Item = BufRef>) {
        self.bufs.extend(bufs);
    }

    pub(super) fn pop_front(&mut self) -> Option<BufRef> {
        self.bufs.pop_front()
    }

    pub(super) fn take(&mut self) -> VecDeque<BufRef> {
        self.armed = false;
        std::mem::take(&mut self.bufs)
    }
}

impl Drop for Refs<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for buf in self.bufs.drain(..) {
            self.reactor.release(buf);
        }
    }
}

/// One arena ref that is released unless it is taken.
pub(super) struct Slot<'a> {
    reactor: &'a Reactor,
    buf: BufRef,
    armed: bool,
}

impl<'a> Slot<'a> {
    pub(super) fn new(reactor: &'a Reactor, buf: BufRef) -> Self {
        Self {
            reactor,
            buf,
            armed: true,
        }
    }

    pub(super) fn get(&self) -> BufRef {
        self.buf
    }

    pub(super) fn release(&mut self) {
        let _ = self.take();
    }

    pub(super) fn take(&mut self) -> BufRef {
        self.armed = false;
        self.buf
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.reactor.release(self.buf);
        }
    }
}

/// The chunks of one pull, releasing any still-unreturned ref when dropped.
pub(super) struct Chunks<'a> {
    reactor: &'a Reactor,
    chunks: Vec<Chunk>,
    armed: bool,
}

impl<'a> Chunks<'a> {
    pub(super) fn new(reactor: &'a Reactor) -> Self {
        Self {
            reactor,
            chunks: Vec::new(),
            armed: true,
        }
    }

    pub(super) fn push(&mut self, chunk: Chunk) {
        self.chunks.push(chunk);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub(super) fn take(&mut self) -> Vec<Chunk> {
        self.armed = false;
        std::mem::take(&mut self.chunks)
    }
}

impl Drop for Chunks<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for chunk in self.chunks.drain(..) {
            if let Chunk::Ref(buf) = chunk {
                self.reactor.release(buf);
            }
        }
    }
}
