use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net_common::arena::TxArena;
use rt_net_common::sys;
use rt_net_common::ws::assembler::{close_payload, WsMessage};
use rt_net_common::ws::frame::{
    encode_frame, encode_frame_rsv1, OP_BINARY, OP_CLOSE, OP_PING, OP_PONG, OP_TEXT,
};
use rt_net_common::ws::{mask, permessage_deflate};
use rt_ring::Reactor;
use tokio::sync::Mutex;

use super::client_io::send_all;
use super::to_io;
use crate::cancel::CancelToken;

/// Connection state shared by the reader and every sender clone: the socket,
/// the transmit arena, and the closed flag. A receive may be waiting while a
/// send runs, so writes take the arena mutex independently of the reader.
pub(crate) struct WsShared {
    pub(crate) reactor: Arc<Reactor>,
    pub(crate) fd: i32,
    tx: Mutex<TxArena>,
    pub(crate) timeout: Duration,
    deflate: bool,
    closed: AtomicBool,
    pub(crate) cancel: Arc<CancelToken>,
}

impl WsShared {
    pub(crate) fn new(
        reactor: Arc<Reactor>,
        fd: i32,
        tx: TxArena,
        timeout: Duration,
        deflate: bool,
    ) -> Self {
        Self {
            reactor,
            fd,
            tx: Mutex::new(tx),
            timeout,
            deflate,
            closed: AtomicBool::new(false),
            cancel: CancelToken::new(),
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

impl Drop for WsShared {
    fn drop(&mut self) {
        sys::close(self.fd);
    }
}

/// The write half of a [`super::WsClient`]. Cloning it is cheap and lets a
/// caller send while another task awaits `recv()`.
#[derive(Clone)]
pub struct WsSender {
    shared: Arc<WsShared>,
}

impl WsSender {
    pub(crate) fn new(shared: Arc<WsShared>) -> Self {
        Self { shared }
    }

    /// Whether the connection has been closed by either side.
    pub fn is_closed(&self) -> bool {
        self.shared.is_closed()
    }

    /// The shared cancellation handle for this connection's pending read.
    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.shared.cancel)
    }

    /// Send a complete application message, masked and compressed if negotiated.
    pub async fn send(&self, msg: &WsMessage) -> io::Result<()> {
        let frame = self.message_frame(msg.opcode(), msg.as_bytes())?;
        self.send_raw(&frame).await
    }

    /// Send a masked text message.
    pub async fn send_text(&self, text: &str) -> io::Result<()> {
        let frame = self.message_frame(OP_TEXT, text.as_bytes())?;
        self.send_raw(&frame).await
    }

    /// Send a masked binary message.
    pub async fn send_binary(&self, bytes: &[u8]) -> io::Result<()> {
        let frame = self.message_frame(OP_BINARY, bytes)?;
        self.send_raw(&frame).await
    }

    /// Send a ping control frame.
    pub async fn send_ping(&self, payload: &[u8]) -> io::Result<()> {
        self.send_control(OP_PING, payload).await
    }

    /// Send a pong control frame.
    pub(super) async fn send_pong(&self, payload: &[u8]) -> io::Result<()> {
        self.send_control(OP_PONG, payload).await
    }

    /// Send a close control frame (does not wait for the peer's echo).
    pub async fn close(&self, code: Option<u16>, reason: &str) -> io::Result<()> {
        let payload = close_payload(code, reason);
        self.shared.mark_closed();
        self.send_control(OP_CLOSE, &payload).await
    }

    async fn send_control(&self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let frame = encode_frame(opcode, true, payload, Some(mask::fresh_key()));
        self.send_raw(&frame).await
    }

    fn message_frame(&self, opcode: u8, payload: &[u8]) -> io::Result<Vec<u8>> {
        let mask = Some(mask::fresh_key());
        if !self.shared.deflate {
            return Ok(encode_frame(opcode, true, payload, mask));
        }
        let compressed = permessage_deflate::compress(payload).map_err(to_io)?;
        Ok(encode_frame_rsv1(opcode, true, &compressed, mask, true))
    }

    async fn send_raw(&self, bytes: &[u8]) -> io::Result<()> {
        let deadline = Instant::now() + self.shared.timeout;
        let mut tx = self.shared.tx.lock().await;
        send_all(
            &self.shared.reactor,
            &mut tx,
            self.shared.fd,
            bytes,
            deadline,
        )
        .await
    }
}
