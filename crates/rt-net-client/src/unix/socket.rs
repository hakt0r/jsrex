use super::*;
use std::net::SocketAddr;
use std::os::unix::io::AsRawFd;
use std::time::Instant;

use rt_ring::{FdRef, Op};

use crate::fetch::cancel_and_reap;
use crate::fetch::transfer::await_op;

impl UnixSocket {
    /// Wrap an already-connected socket descriptor (an accepted or adopted
    /// stream) and prepare its receive and transmit arenas.
    pub(crate) fn from_owned(reactor: Arc<Reactor>, fd: OwnedFd) -> io::Result<Self> {
        reactor.ensure_fd_recv_arena(UNIX_RECV_SLOT, UNIX_RECV_COUNT)?;
        let tx = TxArena::new(Arc::clone(&reactor), UNIX_TX_SLOT, UNIX_TX_COUNT)?;
        Ok(Self {
            reactor,
            fd: Some(fd),
            tx,
            cancel: CancelToken::new(),
            recv_op: None,
            retiring: None,
            inbound: VecDeque::new(),
            eof: false,
        })
    }

    /// The raw OS descriptor backing this stream (for `rt:os.waitAny`).
    pub fn local_fd(&self) -> Option<RawFd> {
        self.fd.as_ref().map(|fd| fd.as_raw_fd())
    }

    /// The credentials of the connected peer (`SO_PEERCRED`).
    pub fn peer_cred(&self) -> io::Result<rt_ring::Ucred> {
        rt_ring::net::peer_cred(self.descriptor()?)
    }

    /// The connected peer address when this stream is a TCP connection.
    pub fn peer_addr(&self) -> io::Result<Option<SocketAddr>> {
        rt_net_common::sys::peer_ip_addr(self.descriptor()?)
    }

    /// Set or clear `TCP_NODELAY` on this stream.
    pub fn set_nodelay(&self, enable: bool) -> io::Result<()> {
        rt_ring::net::set_nodelay(self.descriptor()?, enable)
    }

    /// The shared cancellation handle for this socket's pending receive.
    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.cancel)
    }

    pub(crate) fn descriptor(&self) -> io::Result<RawFd> {
        self.fd
            .as_ref()
            .map(|fd| fd.as_raw_fd())
            .ok_or_else(|| io::Error::other("rt-net unix: socket is closed"))
    }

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

    /// Wait for one message (payload + passed descriptors), `None` at EOF.
    ///
    /// Cancel-safe: an op left armed by a dropped future is adopted by the next
    /// call. A deadline retires the armed receive before returning so raw-fd
    /// polling stays coherent; queued data is preserved for the next call.
    pub async fn recv_msg(&mut self, deadline: Option<Instant>) -> io::Result<Option<UnixMessage>> {
        let deadline = deadline.unwrap_or_else(forever);
        if let Some(message) = self.inbound.pop_front() {
            return Ok(Some(message));
        }
        if self.eof {
            return Ok(None);
        }
        if self.cancel.is_cancelled() {
            return Ok(None);
        }
        self.finish_retiring().await?;
        let mut scratch: Vec<rt_ring::Completion> = Vec::new();
        loop {
            if let Some(message) = self.inbound.pop_front() {
                return Ok(Some(message));
            }
            if self.eof {
                return Ok(None);
            }
            if self.cancel.is_cancelled() {
                return Ok(None);
            }
            let op = match self.recv_op {
                Some(op) => op,
                None => self.arm()?,
            };
            let (terminal, failure, eof) = self.drain_recv(op);
            if terminal {
                self.retire_terminal(op);
            }
            if eof {
                self.eof = true;
            }
            if let Some(message) = self.inbound.pop_front() {
                if !terminal && !self.eof {
                    self.retire(op);
                    self.finish_retiring().await?;
                }
                return Ok(Some(message));
            }
            if self.eof {
                if !terminal {
                    self.retire(op);
                    self.finish_retiring().await?;
                }
                return Ok(None);
            }
            if let Some(result) = failure {
                if self.cancel.is_cancelled() {
                    return Ok(None);
                }
                if !terminal {
                    self.retire(op);
                    self.finish_retiring().await?;
                }
                return Err(errno(result));
            }
            if terminal {
                continue;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                self.retire(op);
                self.finish_retiring().await?;
                return Err(timed_out());
            };
            self.reactor.wait(RECV_POLL.min(remaining)).await?;
            self.reactor.drain_fresh(&mut scratch);
            self.reactor.defer(std::mem::take(&mut scratch));
        }
    }

    /// Nonblocking receive: returns `Ok(None)` immediately when no message is
    /// ready and leaves no receive armed, so `rt:os.waitAny` on `.fd` works.
    pub async fn recv_msg_try(&mut self) -> io::Result<Option<UnixMessage>> {
        if let Some(message) = self.inbound.pop_front() {
            return Ok(Some(message));
        }
        if self.eof {
            return Ok(None);
        }
        if self.cancel.is_cancelled() {
            return Ok(None);
        }
        self.finish_retiring().await?;
        if let Some(op) = self.recv_op {
            if let Some(message) = self.drain_armed(op).await? {
                return Ok(Some(message));
            }
            if self.eof || self.cancel.is_cancelled() {
                return Ok(None);
            }
        }
        match peek_unix(self.descriptor()?, true)? {
            UnixPeek::Empty => Ok(None),
            UnixPeek::Eof => {
                self.eof = true;
                Ok(None)
            }
            UnixPeek::Data => self.recv_msg(None).await,
        }
    }

    async fn drain_armed(&mut self, op: OpId) -> io::Result<Option<UnixMessage>> {
        let mut scratch: Vec<rt_ring::Completion> = Vec::new();
        self.reactor.drain_fresh(&mut scratch);
        self.reactor.defer(std::mem::take(&mut scratch));
        let (terminal, failure, eof) = self.drain_recv(op);
        if terminal {
            self.retire_terminal(op);
        }
        if eof {
            self.eof = true;
        }
        if let Some(message) = self.inbound.pop_front() {
            if !terminal && !self.eof {
                self.retire(op);
                self.finish_retiring().await?;
            }
            return Ok(Some(message));
        }
        if self.eof {
            if !terminal {
                self.retire(op);
                self.finish_retiring().await?;
            }
            return Ok(None);
        }
        if let Some(result) = failure {
            if !terminal {
                self.retire(op);
                self.finish_retiring().await?;
            }
            if self.cancel.is_cancelled() {
                return Ok(None);
            }
            return Err(errno(result));
        }
        if !terminal {
            self.retire(op);
            self.finish_retiring().await?;
        }
        Ok(self.inbound.pop_front())
    }

    /// Cancel every receive and close the descriptor.
    pub async fn close(&mut self) {
        self.cancel.cancel();
        if let Some(op) = self.recv_op.take() {
            self.retiring = Some(op);
        }
        if let Some(op) = self.retiring.take() {
            cancel_and_reap(&self.reactor, op).await;
            self.cancel.track(None);
        }
        self.release_inbound();
        self.fd = None;
    }

    pub(crate) fn arm(&mut self) -> io::Result<OpId> {
        let op = self.reactor.submit_watched(Op::RecvMsgFd {
            fd: FdRef::raw(self.descriptor()?),
            empty_ok: false,
        })?;
        self.recv_op = Some(op);
        self.cancel.track(Some(op));
        Ok(op)
    }

    pub(crate) fn drain_recv(&mut self, op: OpId) -> (bool, Option<i32>, bool) {
        let mut terminal = false;
        let mut failure = None;
        let mut eof = false;
        while let Some(completion) = self.reactor.take_completion(op) {
            terminal |= !completion.more();
            if completion.result == 0 {
                eof = true;
            } else if completion.result < 0 {
                failure = Some(completion.result);
            }
        }
        for (data, fds) in self.reactor.take_refs_fds(op) {
            if data.len == 0 && fds.is_empty() {
                self.reactor.release(data);
                eof = true;
                continue;
            }
            self.inbound.push_back(UnixMessage { data, fds });
        }
        (terminal, failure, eof)
    }

    pub(crate) fn retire(&mut self, op: OpId) {
        self.recv_op = None;
        self.retiring = Some(op);
        let _ = self.reactor.submit(Op::Cancel { target: op });
    }

    pub(crate) fn retire_terminal(&mut self, op: OpId) {
        self.recv_op = None;
        self.cancel.track(None);
        self.reactor.unwatch_op(op);
    }

    pub(crate) async fn finish_retiring(&mut self) -> io::Result<()> {
        let Some(op) = self.retiring else {
            return Ok(());
        };
        let mut scratch: Vec<rt_ring::Completion> = Vec::new();
        let deadline = Instant::now() + RETIRE_BUDGET;
        let mut result = Ok(());
        loop {
            let (terminal, _, eof) = self.drain_recv(op);
            if eof {
                self.eof = true;
            }
            if terminal || Instant::now() >= deadline {
                break;
            }
            if let Err(error) = self.reactor.wait(RECV_POLL).await {
                result = Err(error);
                break;
            }
            self.reactor.drain_fresh(&mut scratch);
            self.reactor.defer(std::mem::take(&mut scratch));
        }
        self.reactor.unwatch_op(op);
        self.retiring = None;
        self.cancel.track(None);
        result
    }

    pub(crate) fn release_inbound(&mut self) {
        while let Some(message) = self.inbound.pop_front() {
            self.reactor.release(message.data);
        }
    }

    /// Release a delivered message's payload slot (descriptors drop with it).
    pub fn release_message(&mut self, message: UnixMessage) {
        self.reactor.release(message.data);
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

impl Drop for UnixSocket {
    fn drop(&mut self) {
        for op in [self.recv_op.take(), self.retiring.take()]
            .into_iter()
            .flatten()
        {
            self.reactor.unwatch_op(op);
            let _ = self.reactor.submit(Op::Cancel { target: op });
        }
        self.release_inbound();
    }
}

pub(crate) fn errno(result: i32) -> io::Error {
    io::Error::from_raw_os_error(-result)
}

pub(crate) fn forever() -> Instant {
    Instant::now() + Duration::from_secs(60 * 60 * 24 * 365)
}

pub(crate) fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "rt-net unix: operation timed out")
}
