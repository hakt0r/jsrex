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
        map.entry(id).or_insert_with(|| Upload {
            chunks: VecDeque::new(),
            ended: false,
            cancelled: false,
            waker: None,
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::time::Duration;

    fn run<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("build runtime")
            .block_on(future)
    }

    fn next_chunk(id: u32) -> io::Result<Option<Vec<u8>>> {
        run(async {
            tokio::time::timeout(
                Duration::from_secs(1),
                std::future::poll_fn(|cx| poll_upload(id, cx)),
            )
            .await
            .expect("upload stalled")
        })
    }

    #[test]
    fn registering_again_keeps_a_chunk_pushed_before_start() {
        register_upload(501);
        push_upload(501, b"first".to_vec(), true);
        register_upload(501);
        let chunk = next_chunk(501).expect("poll").expect("chunk");
        assert_eq!(chunk, b"first");
        assert!(next_chunk(501).expect("poll").is_none());
    }

    #[test]
    fn a_finished_upload_is_no_longer_known() {
        register_upload(502);
        push_upload(502, Vec::new(), true);
        assert!(next_chunk(502).expect("poll").is_none());
        let error = next_chunk(502).expect_err("unknown after finish");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
