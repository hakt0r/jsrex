use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Mutex, OnceLock};
use std::task::{Context, Poll, Waker};

struct Upload {
    chunks: VecDeque<Vec<u8>>,
    ended: bool,
    cancelled: bool,
    waker: Option<Waker>,
}

fn uploads() -> &'static Mutex<HashMap<u32, Upload>> {
    static UPLOADS: OnceLock<Mutex<HashMap<u32, Upload>>> = OnceLock::new();
    UPLOADS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_upload(id: u32) {
    if let Ok(mut map) = uploads().lock() {
        map.insert(
            id,
            Upload {
                chunks: VecDeque::new(),
                ended: false,
                cancelled: false,
                waker: None,
            },
        );
    }
}

pub fn push_upload(id: u32, bytes: Vec<u8>, end: bool) {
    let Ok(mut map) = uploads().lock() else {
        return;
    };
    let Some(upload) = map.get_mut(&id) else {
        return;
    };
    if upload.cancelled || upload.ended {
        return;
    }
    if !bytes.is_empty() {
        upload.chunks.push_back(bytes);
    }
    upload.ended |= end;
    if let Some(waker) = upload.waker.take() {
        waker.wake();
    }
}

pub fn cancel_upload(id: u32) {
    let Ok(mut map) = uploads().lock() else {
        return;
    };
    let Some(upload) = map.get_mut(&id) else {
        return;
    };
    upload.cancelled = true;
    upload.chunks.clear();
    upload.ended = true;
    if let Some(waker) = upload.waker.take() {
        waker.wake();
    }
}

pub(crate) fn poll_upload(id: u32, cx: &mut Context<'_>) -> Poll<io::Result<Option<Vec<u8>>>> {
    let Ok(mut map) = uploads().lock() else {
        return Poll::Ready(Err(poisoned()));
    };
    let Some(upload) = map.get_mut(&id) else {
        return Poll::Ready(Err(unknown()));
    };
    if upload.cancelled {
        map.remove(&id);
        return Poll::Ready(Err(cancelled()));
    }
    if let Some(bytes) = upload.chunks.pop_front() {
        return Poll::Ready(Ok(Some(bytes)));
    }
    if upload.ended {
        map.remove(&id);
        return Poll::Ready(Ok(None));
    }
    upload.waker = Some(cx.waker().clone());
    Poll::Pending
}

fn poisoned() -> io::Error {
    io::Error::new(io::ErrorKind::Other, "rt-net fetch: upload queue poisoned")
}

fn unknown() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "rt-net fetch: unknown upload")
}

fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "rt-net fetch: upload cancelled",
    )
}
