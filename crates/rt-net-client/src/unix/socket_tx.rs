use super::*;
use std::time::Instant;

use rt_ring::{FdRef, Op};

use crate::fetch::cancel_and_reap;
use crate::fetch::transfer::await_op;

use super::socket::{errno, forever};

impl UnixSocket {
    /// Send `data`, attaching `fds` to the first write, and return the byte
    /// count. Partial writes loop; `deadline` bounds the whole send.
    pub async fn send_msg(
        &mut self,
        data: &[u8],
        fds: &[RawFd],
        deadline: Option<Instant>,
    ) -> io::Result<usize> {
        let deadline = deadline.unwrap_or_else(forever);
        if data.is_empty() {
            if fds.is_empty() {
                return Ok(0);
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt-net unix: cannot pass descriptors without data",
            ));
        }
        let fd = self.descriptor()?;
        let mut offset = 0usize;
        let mut pending_fds: &[RawFd] = fds;
        while offset < data.len() {
            let end = (offset + self.tx.slot_size()).min(data.len());
            let chunk = &data[offset..end];
            let slot = self.tx.alloc().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "rt-net unix: transmit arena exhausted",
                )
            })?;
            let off = self.tx.slot_offset(slot);
            self.tx.slice_mut(off, chunk.len()).copy_from_slice(chunk);
            let buf = self.tx.buf_ref(slot, 0, chunk.len());
            let op = self.reactor.submit(Op::SendMsgFd {
                fd: FdRef::raw(fd),
                buf,
                fds: pending_fds.to_vec(),
            });
            let outcome = match op {
                Ok(op) => {
                    let result = await_op(&self.reactor, op, deadline).await;
                    if result.is_err() {
                        cancel_and_reap(&self.reactor, op).await;
                    }
                    result
                }
                Err(error) => Err(error),
            };
            self.tx.free(slot);
            let completion = outcome?;
            if completion.result < 0 {
                let code = -completion.result;
                if code == libc::EINTR {
                    continue;
                }
                if code == libc::EAGAIN || code == libc::EWOULDBLOCK {
                    self.wait_writable(deadline).await?;
                    continue;
                }
                return Err(errno(completion.result));
            }
            if completion.result == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "rt-net unix: peer closed during send",
                ));
            }
            offset += completion.result as usize;
            pending_fds = &[];
        }
        Ok(offset)
    }

    pub(crate) async fn wait_writable(&self, deadline: Instant) -> io::Result<()> {
        let fd = self.descriptor()?;
        let op = self.reactor.submit(Op::WaitFd {
            fd: FdRef::raw(fd),
            events: libc::POLLOUT as u32,
            multishot: false,
        })?;
        let completion = await_op(&self.reactor, op, deadline).await;
        let completion = match completion {
            Ok(completion) => completion,
            Err(error) => {
                cancel_and_reap(&self.reactor, op).await;
                return Err(error);
            }
        };
        if completion.result < 0 {
            return Err(errno(completion.result));
        }
        let revents = completion.result as u32;
        let blocked = (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) as u32;
        if revents & libc::POLLOUT as u32 == 0 && revents & blocked != 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "rt-net unix: socket closed while waiting to write",
            ));
        }
        Ok(())
    }
}
