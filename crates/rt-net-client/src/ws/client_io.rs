use std::io;
use std::time::Instant;

use rt_ring::{FdRef, Op, Reactor};

use crate::fetch::transfer::await_op;
use rt_net_common::arena::TxArena;

pub(super) async fn send_all(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    let mut slot = Slot::new(tx)?;
    send_slots(reactor, &mut slot, fd, bytes, deadline).await
}

async fn send_slots(
    reactor: &Reactor,
    slot: &mut Slot<'_>,
    fd: i32,
    bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    let mut sent = 0;
    while sent < bytes.len() {
        let chunk = (bytes.len() - sent).min(slot.capacity());
        slot.fill(&bytes[sent..sent + chunk]);
        send_slot(reactor, slot.view(), fd, slot.id(), chunk, deadline).await?;
        sent += chunk;
    }
    Ok(())
}

async fn send_slot(
    reactor: &Reactor,
    tx: &TxArena,
    fd: i32,
    slot: u32,
    len: usize,
    deadline: Instant,
) -> io::Result<()> {
    let mut done = 0;
    while done < len {
        let buf = tx.buf_ref(slot, done, len - done);
        let op = reactor.submit_watched(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        })?;
        let completion = await_op(reactor, op, deadline).await?;
        if completion.result <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "rt-net websocket: peer closed while sending",
            ));
        }
        done += completion.result as usize;
    }
    Ok(())
}

/// One allocated transmit slot, returned to the arena on every exit path.
struct Slot<'a> {
    tx: &'a mut TxArena,
    id: u32,
}

impl<'a> Slot<'a> {
    fn new(tx: &'a mut TxArena) -> io::Result<Self> {
        let id = tx.alloc().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-net websocket: transmit arena exhausted",
            )
        })?;
        Ok(Self { tx, id })
    }

    fn id(&self) -> u32 {
        self.id
    }

    fn capacity(&self) -> usize {
        self.tx.slot_size()
    }

    fn fill(&mut self, bytes: &[u8]) {
        let off = self.tx.slot_offset(self.id);
        self.tx.slice_mut(off, bytes.len()).copy_from_slice(bytes);
    }

    fn view(&self) -> &TxArena {
        self.tx
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.tx.free(self.id);
    }
}
