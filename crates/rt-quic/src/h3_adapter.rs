//! The `h3::quic` adapter over `quinn-proto` (ADR-0004).
//!
//! `h3` is generic over the traits in [`h3::quic`]; `h3-quinn` implements them
//! over the full `quinn` crate (which owns a tokio UDP socket). We implement them
//! over the runtime-free `quinn-proto` state machine instead.
//!
//! `quinn-proto` streams are **synchronous and borrow-based**: `conn.send_stream(id)`
//! returns a temporary that borrows the connection. So a stream handle here owns
//! just the shared connection (`Rc<RefCell<Connection>>`) and the stream id, and
//! borrows the connection briefly per poll — exactly the discipline `rt-http`'s
//! `http2/io.rs` uses for `h2`.

use std::cell::RefCell;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::Instant;

use bytes::{Buf, Bytes};
use h3::error::Code;
use h3::quic::{
    BidiStream, ConnectionErrorIncoming, OpenStreams, RecvStream, SendStream, StreamErrorIncoming,
    StreamId, WriteBuf,
};
use quinn_proto::{Dir, FinishError, ReadError, ReadableError, VarInt, WriteError};

use crate::waker::TickWaker;

/// The shared QUIC connection plus the tick's `now` (needed by `close`/timers).
pub(crate) struct ConnShared {
    pub(crate) conn: quinn_proto::Connection,
    pub(crate) now: Instant,
}

/// The h3 `Connection`/`OpenStreams` adapter. Cheap to clone (one `Rc`).
#[derive(Clone)]
pub(crate) struct QuicConn {
    shared: Rc<RefCell<ConnShared>>,
    waker: TickWaker,
}

impl QuicConn {
    pub(crate) fn new(conn: quinn_proto::Connection, now: Instant, waker: TickWaker) -> Self {
        Self {
            shared: Rc::new(RefCell::new(ConnShared { conn, now })),
            waker,
        }
    }

    pub(crate) fn shared(&self) -> Rc<RefCell<ConnShared>> {
        Rc::clone(&self.shared)
    }

    pub(crate) fn waker(&self) -> &TickWaker {
        &self.waker
    }
}

impl h3::quic::Connection<Bytes> for QuicConn {
    type RecvStream = RecvStreamHandle;
    type OpenStreams = QuicConn;

    fn poll_accept_recv(
        &mut self,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<Self::RecvStream, ConnectionErrorIncoming>> {
        let mut s = self.shared.borrow_mut();
        match s.conn.streams().accept(Dir::Uni) {
            Some(id) => Poll::Ready(Ok(RecvStreamHandle::new(Rc::clone(&self.shared), id))),
            None => Poll::Pending,
        }
    }

    fn poll_accept_bidi(
        &mut self,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<Self::BidiStream, ConnectionErrorIncoming>> {
        let mut s = self.shared.borrow_mut();
        match s.conn.streams().accept(Dir::Bi) {
            Some(id) => Poll::Ready(Ok(BidiStreamHandle::new(Rc::clone(&self.shared), id))),
            None => Poll::Pending,
        }
    }

    fn opener(&self) -> Self::OpenStreams {
        self.clone()
    }
}

impl OpenStreams<Bytes> for QuicConn {
    type SendStream = SendStreamHandle;
    type BidiStream = BidiStreamHandle;

    fn poll_open_bidi(
        &mut self,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<Self::BidiStream, StreamErrorIncoming>> {
        let mut s = self.shared.borrow_mut();
        match s.conn.streams().open(Dir::Bi) {
            Some(id) => Poll::Ready(Ok(BidiStreamHandle::new(Rc::clone(&self.shared), id))),
            None => Poll::Pending,
        }
    }

    fn poll_open_send(
        &mut self,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<Self::SendStream, StreamErrorIncoming>> {
        let mut s = self.shared.borrow_mut();
        match s.conn.streams().open(Dir::Uni) {
            Some(id) => Poll::Ready(Ok(SendStreamHandle::new(Rc::clone(&self.shared), id))),
            None => Poll::Pending,
        }
    }

    fn close(&mut self, code: Code, reason: &[u8]) {
        let mut s = self.shared.borrow_mut();
        let now = s.now;
        let code = VarInt::from_u64(code.value()).unwrap_or(VarInt::MAX);
        s.conn.close(now, code, Bytes::copy_from_slice(reason));
    }
}

/// A unidirectional (or bidirectionally-split) send half.
pub(crate) struct SendStreamHandle {
    shared: Rc<RefCell<ConnShared>>,
    id: quinn_proto::StreamId,
    writing: Option<WriteBuf<Bytes>>,
}

impl SendStreamHandle {
    fn new(shared: Rc<RefCell<ConnShared>>, id: quinn_proto::StreamId) -> Self {
        Self {
            shared,
            id,
            writing: None,
        }
    }
}

impl SendStream<Bytes> for SendStreamHandle {
    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        let Self {
            shared,
            id,
            writing,
            ..
        } = self;
        let Some(data) = writing.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let mut s = shared.borrow_mut();
        while data.has_remaining() {
            match s.conn.send_stream(*id).write(data.chunk()) {
                Ok(n) => data.advance(n),
                Err(WriteError::Blocked) => return Poll::Pending,
                Err(e) => return Poll::Ready(Err(write_error(e))),
            }
        }
        drop(s);
        self.writing = None;
        Poll::Ready(Ok(()))
    }

    fn send_data<T: Into<WriteBuf<Bytes>>>(&mut self, data: T) -> Result<(), StreamErrorIncoming> {
        if self.writing.is_some() {
            return Err(StreamErrorIncoming::ConnectionErrorIncoming {
                connection_error: ConnectionErrorIncoming::InternalError(
                    "rt-quic: send_data while stream not ready".to_string(),
                ),
            });
        }
        self.writing = Some(data.into());
        Ok(())
    }

    fn poll_finish(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        let mut s = self.shared.borrow_mut();
        match s.conn.send_stream(self.id).finish() {
            Ok(()) => Poll::Ready(Ok(())),
            Err(FinishError::Stopped(code)) => {
                Poll::Ready(Err(StreamErrorIncoming::StreamTerminated {
                    error_code: code.into_inner(),
                }))
            }
            Err(FinishError::ClosedStream) => Poll::Ready(Err(closed())),
        }
    }

    fn reset(&mut self, reset_code: u64) {
        let mut s = self.shared.borrow_mut();
        let code = VarInt::from_u64(reset_code).unwrap_or(VarInt::MAX);
        let _ = s.conn.send_stream(self.id).reset(code);
    }

    fn send_id(&self) -> StreamId {
        to_h3_id(u64::from(self.id))
    }
}

/// A receive half.
pub(crate) struct RecvStreamHandle {
    shared: Rc<RefCell<ConnShared>>,
    id: quinn_proto::StreamId,
}

impl RecvStreamHandle {
    fn new(shared: Rc<RefCell<ConnShared>>, id: quinn_proto::StreamId) -> Self {
        Self { shared, id }
    }
}

impl RecvStream for RecvStreamHandle {
    type Buf = Bytes;

    fn poll_data(
        &mut self,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<Option<Self::Buf>, StreamErrorIncoming>> {
        let mut s = self.shared.borrow_mut();
        let mut recv = s.conn.recv_stream(self.id);
        let mut chunks = match recv.read(true) {
            Ok(chunks) => chunks,
            Err(ReadableError::ClosedStream) => return Poll::Ready(Err(closed())),
            Err(ReadableError::IllegalOrderedRead) => return Poll::Ready(Err(internal())),
        };
        let result = match chunks.next(usize::MAX) {
            Ok(Some(chunk)) => Ok(Some(chunk.bytes)),
            Ok(None) => Ok(None),
            Err(ReadError::Blocked) => return Poll::Pending,
            Err(e) => Err(read_error(e)),
        };
        let _ = chunks.finalize();
        Poll::Ready(result)
    }

    fn stop_sending(&mut self, error_code: u64) {
        let mut s = self.shared.borrow_mut();
        let code = VarInt::from_u64(error_code).unwrap_or(VarInt::MAX);
        let _ = s.conn.recv_stream(self.id).stop(code);
    }

    fn recv_id(&self) -> StreamId {
        to_h3_id(u64::from(self.id))
    }
}

/// A bidirectional stream: the send and receive halves of one stream id.
pub(crate) struct BidiStreamHandle {
    send: SendStreamHandle,
    recv: RecvStreamHandle,
}

impl BidiStreamHandle {
    fn new(shared: Rc<RefCell<ConnShared>>, id: quinn_proto::StreamId) -> Self {
        Self {
            send: SendStreamHandle::new(Rc::clone(&shared), id),
            recv: RecvStreamHandle::new(shared, id),
        }
    }
}

impl BidiStream<Bytes> for BidiStreamHandle {
    type SendStream = SendStreamHandle;
    type RecvStream = RecvStreamHandle;

    fn split(self) -> (Self::SendStream, Self::RecvStream) {
        (self.send, self.recv)
    }
}

impl SendStream<Bytes> for BidiStreamHandle {
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        self.send.poll_ready(cx)
    }

    fn send_data<T: Into<WriteBuf<Bytes>>>(&mut self, data: T) -> Result<(), StreamErrorIncoming> {
        self.send.send_data(data)
    }

    fn poll_finish(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), StreamErrorIncoming>> {
        self.send.poll_finish(cx)
    }

    fn reset(&mut self, reset_code: u64) {
        self.send.reset(reset_code);
    }

    fn send_id(&self) -> StreamId {
        self.send.send_id()
    }
}

impl RecvStream for BidiStreamHandle {
    type Buf = Bytes;

    fn poll_data(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Option<Self::Buf>, StreamErrorIncoming>> {
        self.recv.poll_data(cx)
    }

    fn stop_sending(&mut self, error_code: u64) {
        self.recv.stop_sending(error_code);
    }

    fn recv_id(&self) -> StreamId {
        self.recv.recv_id()
    }
}

/// `quinn-proto`'s stream ids always fit h3's; the fallback is unreachable but
/// avoids a panic (errors are values, AGENTS §3).
fn to_h3_id(num: u64) -> StreamId {
    match h3::proto::varint::VarInt::from_u64(num) {
        Ok(v) => StreamId::from(v),
        Err(_) => StreamId::from(h3::proto::varint::VarInt::from_u32(0)),
    }
}

fn closed() -> StreamErrorIncoming {
    StreamErrorIncoming::Unknown("rt-quic: closed stream".into())
}

fn internal() -> StreamErrorIncoming {
    StreamErrorIncoming::ConnectionErrorIncoming {
        connection_error: ConnectionErrorIncoming::InternalError(
            "rt-quic: illegal ordered read".to_string(),
        ),
    }
}

fn write_error(e: WriteError) -> StreamErrorIncoming {
    match e {
        WriteError::Stopped(code) => StreamErrorIncoming::StreamTerminated {
            error_code: code.into_inner(),
        },
        WriteError::Blocked => StreamErrorIncoming::Unknown("rt-quic: blocked".into()),
        WriteError::ClosedStream => closed(),
    }
}

fn read_error(e: ReadError) -> StreamErrorIncoming {
    match e {
        ReadError::Reset(code) => StreamErrorIncoming::StreamTerminated {
            error_code: code.into_inner(),
        },
        ReadError::Blocked => StreamErrorIncoming::Unknown("rt-quic: blocked".into()),
    }
}
