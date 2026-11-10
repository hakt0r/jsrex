use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::sync::Arc;

use rt_net::CancelToken;
use rt_ring::{Op, Reactor};
use tokio::sync::Notify;

/// A client connection shared between the ops that drive it.
///
/// The recv op owns the client while it waits, so `close` cannot reach the
/// client directly. It cancels the pending ring read instead; the read resolves,
/// the client is put back, and `take_after_release` hands it to `close`.
pub(crate) struct ClientSlot<T> {
    client: RefCell<Option<T>>,
    closed: Cell<bool>,
    released: Notify,
    reactor: Arc<Reactor>,
    cancel: Arc<CancelToken>,
}

impl<T> ClientSlot<T> {
    pub(crate) fn new(client: T, reactor: Arc<Reactor>, cancel: Arc<CancelToken>) -> Rc<Self> {
        Rc::new(Self {
            client: RefCell::new(Some(client)),
            closed: Cell::new(false),
            released: Notify::new(),
            reactor,
            cancel,
        })
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.get()
    }

    /// Mark the connection closing and interrupt a pending read.
    pub(crate) fn begin_close(&self) {
        self.closed.set(true);
        if let Some(op) = self.cancel.cancel() {
            let _ = self.reactor.submit(Op::Cancel { target: op });
        }
    }

    pub(crate) fn take(&self) -> io::Result<T> {
        self.client.borrow_mut().take().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt:net websocket: an operation is already in flight",
            )
        })
    }

    pub(crate) fn put(&self, client: T) {
        self.client.borrow_mut().replace(client);
        self.released.notify_one();
    }

    /// Wait, without polling, until a cancelled read returns the client.
    pub(crate) async fn take_after_release(&self) -> Option<T> {
        loop {
            if let Some(client) = self.client.borrow_mut().take() {
                return Some(client);
            }
            self.released.notified().await;
        }
    }
}
