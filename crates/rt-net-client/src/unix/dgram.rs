use super::*;
use crate::unix::socket::{errno, forever, timed_out};
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Instant;

use rt_ring::net::{bind_unix, recvmsg_unix_source, set_pass_cred, unix_datagram_socket};
use rt_ring::{BufRef, FdRef, Op, OpId, Ucred};

use crate::fetch::cancel_and_reap;
use crate::fetch::transfer::await_op;

/// One received Unix datagram: a zero-copy payload and its source/credentials.
pub struct UnixDatagramMessage {
    pub data: BufRef,
    pub from: Option<UnixAddress>,
    pub cred: Option<Ucred>,
}

/// A bound AF_UNIX datagram socket driven by the reactor.
pub struct UnixDatagram {
    reactor: Arc<Reactor>,
    fd: Option<OwnedFd>,
    tx: TxArena,
    cancel: Arc<CancelToken>,
    recv_op: Option<OpId>,
    retiring: Option<OpId>,
    inbound: VecDeque<UnixDatagramMessage>,
}

impl UnixDatagram {
    /// Create and bind a datagram socket on a Unix path or abstract address.
    pub fn bind(
        reactor: Arc<Reactor>,
        address: &UnixAddress,
        mode: Option<u32>,
        pass_cred: bool,
    ) -> io::Result<Self> {
        let raw = unix_datagram_socket()?;
        // SAFETY: `unix_datagram_socket` returned a fresh owned fd.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        bind_unix(fd.as_raw_fd(), address)?;
        if let Some(mode) = mode {
            chmod_address(address, mode)?;
        }
        Self::prepare(reactor, fd, pass_cred)
    }

    /// Adopt an inherited datagram descriptor.
    pub fn from_owned(
        reactor: Arc<Reactor>,
        fd: OwnedFd,
        pass_cred: bool,
    ) -> io::Result<Self> {
        ensure_nonblocking(fd.as_raw_fd())?;
        Self::prepare(reactor, fd, pass_cred)
    }

    fn prepare(
        reactor: Arc<Reactor>,
        fd: OwnedFd,
        pass_cred: bool,
    ) -> io::Result<Self> {
        if pass_cred {
            set_pass_cred(fd.as_raw_fd(), true)?;
        }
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
        })
    }

    pub fn local_fd(&self) -> Option<RawFd> {
        self.fd.as_ref().map(|fd| fd.as_raw_fd())
    }

    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.cancel)
    }

    fn descriptor(&self) -> io::Result<RawFd> {
        self.fd
            .as_ref()
            .map(|fd| fd.as_raw_fd())
            .ok_or_else(|| io::Error::other("rt-net unix dgram: socket is closed"))
    }

    /// Send one datagram to `to`.
    pub async fn send_to(
        &mut self,
        data: &[u8],
        to: &UnixAddress,
        deadline: Option<Instant>,
    ) -> io::Result<usize> {
        if data.len() > self.tx.slot_size() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt-net unix dgram: datagram exceeds the transmit slot",
            ));
        }
        let fd = self.descriptor()?;
        let addr = to.sockaddr()?;
        let slot = self.tx.alloc().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-net unix dgram: transmit arena exhausted",
            )
        })?;
        let off = self.tx.slot_offset(slot);
        self.tx.slice_mut(off, data.len()).copy_from_slice(data);
        let buf = self.tx.buf_ref(slot, 0, data.len());
        let op = self.reactor.submit(Op::SendTo {
            fd: FdRef::raw(fd),
            buf,
            addr,
        });
        let (op_id, result) = match op {
            Ok(op_id) => (
                Some(op_id),
                await_op(&self.reactor, op_id, deadline.unwrap_or_else(forever)).await,
            ),
            Err(error) => (None, Err(error)),
        };
        if result.is_err() {
            if let Some(op_id) = op_id {
                cancel_and_reap(&self.reactor, op_id).await;
            }
        }
        self.tx.free(slot);
        let completion = result?;
        if completion.result < 0 {
            return Err(errno(completion.result));
        }
        Ok(completion.result as usize)
    }

    /// Receive one datagram, `None` on close or (with `nonblocking`) no data.
    pub async fn recv_from(
        &mut self,
        deadline: Option<Instant>,
        nonblocking: bool,
    ) -> io::Result<Option<UnixDatagramMessage>> {
        if nonblocking {
            return self.recv_from_try().await;
        }
        self.recv_from_blocking(deadline).await
    }

    async fn recv_from_blocking(
        &mut self,
        deadline: Option<Instant>,
    ) -> io::Result<Option<UnixDatagramMessage>> {
        let deadline = deadline.unwrap_or_else(forever);
        if let Some(message) = self.inbound.pop_front() {
            return Ok(Some(message));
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
            if self.cancel.is_cancelled() {
                return Ok(None);
            }
            let op = match self.recv_op {
                Some(op) => op,
                None => self.arm()?,
            };
            let (terminal, failure) = self.drain_recv(op);
            if terminal {
                self.retire_terminal(op);
            }
            if let Some(message) = self.inbound.pop_front() {
                if !terminal {
                    self.retire(op);
                    self.finish_retiring().await?;
                }
                return Ok(Some(message));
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

    async fn recv_from_try(&mut self) -> io::Result<Option<UnixDatagramMessage>> {
        if let Some(message) = self.inbound.pop_front() {
            return Ok(Some(message));
        }
        if self.cancel.is_cancelled() {
            return Ok(None);
        }
        self.finish_retiring().await?;
        if let Some(op) = self.recv_op {
            if let Some(message) = self.drain_armed(op).await? {
                return Ok(Some(message));
            }
            if self.cancel.is_cancelled() {
                return Ok(None);
            }
        }
        match peek_unix(self.descriptor()?, false)? {
            UnixPeek::Empty => Ok(None),
            UnixPeek::Eof | UnixPeek::Data => self.recv_from_blocking(None).await,
        }
    }

    async fn drain_armed(&mut self, op: OpId) -> io::Result<Option<UnixDatagramMessage>> {
        let mut scratch: Vec<rt_ring::Completion> = Vec::new();
        self.reactor.drain_fresh(&mut scratch);
        self.reactor.defer(std::mem::take(&mut scratch));
        let (terminal, failure) = self.drain_recv(op);
        if terminal {
            self.retire_terminal(op);
        }
        if let Some(message) = self.inbound.pop_front() {
            if !terminal {
                self.retire(op);
                self.finish_retiring().await?;
            }
            return Ok(Some(message));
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

    /// Cancel any receive and close the descriptor.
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

    pub fn release_message(&mut self, message: UnixDatagramMessage) {
        self.reactor.release(message.data);
    }

    fn arm(&mut self) -> io::Result<OpId> {
        let op = self.reactor.submit_watched(Op::RecvMsgFd {
            fd: FdRef::raw(self.descriptor()?),
            empty_ok: true,
        })?;
        self.recv_op = Some(op);
        self.cancel.track(Some(op));
        Ok(op)
    }

    fn drain_recv(&mut self, op: OpId) -> (bool, Option<i32>) {
        let mut terminal = false;
        let mut failure = None;
        while let Some(completion) = self.reactor.take_completion(op) {
            terminal |= !completion.more();
            if completion.result < 0 {
                failure = Some(completion.result);
            }
        }
        for (data, fds, cred) in self.reactor.take_refs_fds_creds(op) {
            drop(fds);
            let from = recvmsg_unix_source(self.reactor.arena(data.arena), data);
            self.inbound.push_back(UnixDatagramMessage { data, from, cred });
        }
        (terminal, failure)
    }

    fn retire(&mut self, op: OpId) {
        self.recv_op = None;
        self.retiring = Some(op);
        let _ = self.reactor.submit(Op::Cancel { target: op });
    }

    fn retire_terminal(&mut self, op: OpId) {
        self.recv_op = None;
        self.cancel.track(None);
        self.reactor.unwatch_op(op);
    }

    async fn finish_retiring(&mut self) -> io::Result<()> {
        let Some(op) = self.retiring else {
            return Ok(());
        };
        let mut scratch: Vec<rt_ring::Completion> = Vec::new();
        let deadline = Instant::now() + RETIRE_BUDGET;
        let mut result = Ok(());
        loop {
            let (terminal, _) = self.drain_recv(op);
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

    fn release_inbound(&mut self) {
        while let Some(message) = self.inbound.pop_front() {
            self.reactor.release(message.data);
        }
    }
}

impl Drop for UnixDatagram {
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
