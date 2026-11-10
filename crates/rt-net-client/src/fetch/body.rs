use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{BufRef, FdRef, Op, OpId, Reactor};

use rt_net_common::sys;

use super::decode::BodyDecoder;
use super::guard::Chunks;
use super::head::{BodyKind, ParsedHead};
use super::stream::{register_stream, BodyStream, Chunk, Pulled};

pub(super) const IDLE_WAIT: Duration = Duration::from_millis(50);

/// The body bytes and framing state chosen for a response, handed to [`spawn`].
pub(super) struct Opened {
    pub(super) source: Source,
    pub(super) cur: Option<Cur>,
    pub(super) pre: Vec<u8>,
    pub(super) pending: VecDeque<BufRef>,
    pub(super) copied: bool,
    pub(super) deadline: Instant,
}

/// Register a live HTTP/1.1 body driver and return its stream id.
pub(super) fn spawn(
    reactor: Arc<Reactor>,
    fd: i32,
    recv_op: OpId,
    timeout: Duration,
    opened: Opened,
) -> u64 {
    register_stream(Box::new(H1Stream {
        reactor,
        fd,
        recv_op,
        timeout,
        deadline: opened.deadline,
        source: opened.source,
        cur: opened.cur,
        pending: opened.pending,
        pre: opened.pre,
        copied: opened.copied,
        eof: false,
        done: false,
    }))
}

pub(super) fn choose_source(head: &ParsedHead) -> Source {
    match head.kind {
        BodyKind::Chunked => Source::Copied(BodyDecoder::new(BodyKind::Chunked)),
        BodyKind::Length(0) => Source::RefLen(0),
        BodyKind::Length(n) => Source::RefLen(n),
        BodyKind::Eof => Source::RefEof,
    }
}

pub(super) fn slot_bytes(reactor: &Reactor, buf: BufRef) -> &[u8] {
    let arena = reactor.arena(buf.arena);
    &arena[buf.offset as usize..buf.offset as usize + buf.len as usize]
}

pub(super) fn timeout() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "rt-net fetch: response timed out")
}

pub(super) fn unexpected_eof() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "rt-net fetch: connection closed before a complete response",
    )
}

pub(super) struct Cur {
    pub(super) buf: BufRef,
    pub(super) pos: usize,
}

pub(super) enum Source {
    RefLen(usize),
    RefEof,
    Copied(BodyDecoder),
}

/// A live HTTP/1.1 response body.
struct H1Stream {
    reactor: Arc<Reactor>,
    fd: i32,
    recv_op: OpId,
    timeout: Duration,
    deadline: Instant,
    source: Source,
    cur: Option<Cur>,
    pending: VecDeque<BufRef>,
    pre: Vec<u8>,
    copied: bool,
    eof: bool,
    done: bool,
}

impl BodyStream for H1Stream {
    fn pull<'a>(&'a mut self) -> Pin<Box<dyn Future<Output = io::Result<Pulled>> + 'a>> {
        Box::pin(self.next())
    }

    fn cancel(&mut self) {
        self.close();
    }
}

impl Drop for H1Stream {
    fn drop(&mut self) {
        self.close();
    }
}

impl H1Stream {
    async fn next(&mut self) -> io::Result<Pulled> {
        let reactor = Arc::clone(&self.reactor);
        let mut chunks = Chunks::new(&reactor);
        loop {
            if let Some(cur) = self.cur.take() {
                self.consume_ref(cur, &mut chunks)?;
            } else if !self.pre.is_empty() {
                let bytes = std::mem::take(&mut self.pre);
                self.feed_copied(&bytes, &mut chunks)?;
            } else if let Some(buf) = self.pending.pop_front() {
                if self.copied {
                    self.consume_copied(buf, &mut chunks)?;
                } else {
                    self.cur = Some(Cur { buf, pos: 0 });
                    continue;
                }
            } else if self.eof || matches!(self.source, Source::RefLen(0)) {
                self.finish_eof()?;
                return Ok(Pulled {
                    chunks: chunks.take(),
                    done: self.done,
                });
            } else {
                self.fill()?;
                if self.cur.is_none() && self.pending.is_empty() && self.pre.is_empty() && !self.eof
                {
                    if Instant::now() >= self.deadline {
                        return Err(timeout());
                    }
                    self.reactor.wait(IDLE_WAIT).await?;
                }
                continue;
            }
            if !chunks.is_empty() || self.done {
                return Ok(Pulled {
                    chunks: chunks.take(),
                    done: self.done,
                });
            }
        }
    }

    fn consume_ref(&mut self, cur: Cur, chunks: &mut Chunks<'_>) -> io::Result<()> {
        let len = cur.buf.len as usize;
        if cur.pos >= len {
            self.reactor.release(cur.buf);
            return Ok(());
        }
        match &mut self.source {
            Source::RefLen(remaining) => {
                let take = (*remaining).min(len - cur.pos);
                if take > 0 {
                    chunks.push(Chunk::Ref(sub(cur.buf, cur.pos, take)));
                    *remaining -= take;
                } else {
                    self.reactor.release(cur.buf);
                }
                if *remaining == 0 {
                    self.done = true;
                }
            }
            Source::RefEof => chunks.push(Chunk::Ref(sub(cur.buf, cur.pos, len - cur.pos))),
            Source::Copied(_) => self.reactor.release(cur.buf),
        }
        Ok(())
    }

    fn consume_copied(&mut self, buf: BufRef, chunks: &mut Chunks<'_>) -> io::Result<()> {
        let bytes = slot_bytes(&self.reactor, buf).to_vec();
        self.reactor.release(buf);
        self.feed_copied(&bytes, chunks)
    }

    fn feed_copied(&mut self, bytes: &[u8], chunks: &mut Chunks<'_>) -> io::Result<()> {
        let Source::Copied(body) = &mut self.source else {
            return Ok(());
        };
        let (data, done) = body.push(bytes)?;
        if !data.is_empty() {
            chunks.push(Chunk::Owned(data));
        }
        if done {
            self.done = true;
        }
        Ok(())
    }

    fn fill(&mut self) -> io::Result<()> {
        self.reactor.watch_op(self.recv_op);
        let mut got = false;
        let mut eof = false;
        let mut rearm = false;
        for pass in 0..2 {
            while let Some(c) = self.reactor.take_completion(self.recv_op) {
                if c.result > 0 {
                    got = true;
                    rearm |= !c.more();
                } else if c.result == 0 {
                    eof = true;
                } else if c.result == -libc::ENOBUFS {
                    rearm = true;
                } else {
                    return Err(io::Error::from_raw_os_error(-c.result));
                }
            }
            if pass == 0 {
                let mut scratch = Vec::new();
                self.reactor.drain_fresh(&mut scratch);
                self.reactor.defer(scratch);
            }
        }
        if got {
            for r in self.reactor.take_refs(self.recv_op) {
                if r.len > 0 {
                    self.pending.push_back(r);
                } else {
                    self.reactor.release(r);
                }
            }
            self.deadline = Instant::now() + self.timeout;
        }
        if rearm {
            self.reactor.unwatch_op(self.recv_op);
            self.recv_op = self.reactor.submit(Op::Recv {
                fd: FdRef::raw(self.fd),
            })?;
            self.reactor.watch_op(self.recv_op);
        }
        if eof {
            self.eof = true;
        }
        Ok(())
    }

    fn finish_eof(&mut self) -> io::Result<()> {
        if self.done {
            return Ok(());
        }
        match &self.source {
            Source::RefEof => self.done = true,
            Source::RefLen(remaining) if *remaining == 0 => self.done = true,
            Source::RefLen(_) => return Err(unexpected_eof()),
            Source::Copied(body) if body.ended_at_eof() => self.done = true,
            Source::Copied(_) => return Err(unexpected_eof()),
        }
        Ok(())
    }

    fn close(&mut self) {
        if self.fd >= 0 {
            let _ = self.reactor.submit(Op::Cancel {
                target: self.recv_op,
            });
            self.reactor.unwatch_op(self.recv_op);
            sys::close(self.fd);
            self.fd = -1;
        }
        if let Some(cur) = self.cur.take() {
            self.reactor.release(cur.buf);
        }
        while let Some(r) = self.pending.pop_front() {
            self.reactor.release(r);
        }
    }
}

fn sub(buf: BufRef, pos: usize, len: usize) -> BufRef {
    BufRef {
        arena: buf.arena,
        offset: buf.offset + pos as u32,
        len: len as u32,
    }
}
