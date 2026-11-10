use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;

use rt_ring::BufRef;

/// One delivered piece of a streaming body: a zero-copy arena reference, or an
/// explicitly copied buffer (chunked/stitched bodies).
pub enum Chunk {
    Ref(BufRef),
    Owned(Vec<u8>),
}

/// Everything a streaming body produced in one pull: the chunks now available
/// (one drain's worth, at least one) and whether the body has ended.
pub struct Pulled {
    pub chunks: Vec<Chunk>,
    pub done: bool,
}

/// A live response body, pulled once per op call. A `pull` resolves when at
/// least one chunk is ready or the body ends. Implemented by the plaintext
/// (`rt-net`) and TLS (`rt-http`) clients; the driver lives in this registry
/// between pulls.
pub trait BodyStream: 'static {
    fn pull<'a>(&'a mut self) -> Pin<Box<dyn Future<Output = io::Result<Pulled>> + 'a>>;
    fn cancel(&mut self);
}

thread_local! {
    static STREAMS: RefCell<HashMap<u64, Box<dyn BodyStream>>> = RefCell::new(HashMap::new());
    static NEXT_ID: RefCell<u64> = const { RefCell::new(1) };
}

/// Register a live body and return the id used to pull it.
pub fn register_stream(driver: Box<dyn BodyStream>) -> u64 {
    let id = NEXT_ID.with(|n| {
        let mut n = n.borrow_mut();
        let id = *n;
        *n += 1;
        id
    });
    STREAMS.with(|s| s.borrow_mut().insert(id, driver));
    id
}

/// Drop a live body without pulling again.
pub fn cancel_stream(id: u64) {
    if let Some(mut driver) = STREAMS.with(|s| s.borrow_mut().remove(&id)) {
        driver.cancel();
    }
}

/// Pull the next batch for `id`, re-registering the driver until it is done.
pub async fn pull_stream(id: u64) -> io::Result<Pulled> {
    let mut driver = STREAMS
        .with(|s| s.borrow_mut().remove(&id))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "rt-net fetch: unknown stream"))?;
    let result = driver.pull().await;
    if matches!(&result, Ok(pulled) if !pulled.done) {
        STREAMS.with(|s| s.borrow_mut().insert(id, driver));
    }
    result
}
