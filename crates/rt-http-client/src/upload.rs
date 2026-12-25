//! Client request-body upload queues.
//!
//! One bounded queue per live `POST`/`PUT` body. JS pushes a chunk and awaits
//! the native acknowledgement; the transport pulls the next chunk as it sends,
//! so the queue never holds more than one chunk above [`MAX_QUEUED`] and a slow
//! uplink pushes back on the producer instead of buffering the whole body.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Mutex, OnceLock};
use std::task::{Context, Poll, Waker};
use std::time::Instant;

/// Bytes one upload may queue before the next push waits for the sender.
const MAX_QUEUED: usize = 256 * 1024;

struct Upload {
    chunks: VecDeque<Vec<u8>>,
    queued: usize,
    ended: bool,
    cancelled: bool,
    pull_waker: Option<Waker>,
    push_waker: Option<Waker>,
}

fn uploads() -> &'static Mutex<HashMap<u32, Upload>> {
    static UPLOADS: OnceLock<Mutex<HashMap<u32, Upload>>> = OnceLock::new();
    UPLOADS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Create the queue for `id` before the request starts sending.
pub fn register_upload(id: u32) {
    if let Ok(mut map) = uploads().lock() {
        map.entry(id).or_insert_with(|| Upload {
            chunks: VecDeque::new(),
            queued: 0,
            ended: false,
            cancelled: false,
            pull_waker: None,
            push_waker: None,
        });
    }
}

/// Abort the queue, waking a blocked sender and any blocked pushes.
pub fn cancel_upload(id: u32) {
    let Ok(mut map) = uploads().lock() else {
        return;
    };
    let Some(upload) = map.get_mut(&id) else {
        return;
    };
    upload.cancelled = true;
    upload.queued = 0;
    upload.chunks.clear();
    upload.ended = true;
    let watched = upload.pull_waker.is_some() || upload.push_waker.is_some();
    wake(&mut upload.pull_waker);
    wake(&mut upload.push_waker);
    if !watched {
        map.remove(&id);
    }
}

/// Append `bytes` to the queue, waiting while the sender is behind.
///
/// Resolves once the chunk is queued, so a producer that awaits every push
/// cannot outrun the uplink.
pub async fn push_upload(id: u32, bytes: Vec<u8>, end: bool) -> io::Result<()> {
    let mut pending = Some((bytes, end));
    std::future::poll_fn(|cx| poll_push(id, &mut pending, cx)).await
}

/// The next chunk, or `None` once the producer ended the body.
pub(crate) async fn next_upload(id: u32, deadline: Instant) -> io::Result<Option<Vec<u8>>> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let wait = std::future::poll_fn(|cx| poll_next(id, cx));
    match tokio::time::timeout(remaining, wait).await {
        Ok(result) => result,
        Err(_) => Err(timed_out()),
    }
}

fn poll_push(
    id: u32,
    pending: &mut Option<(Vec<u8>, bool)>,
    cx: &mut Context<'_>,
) -> Poll<io::Result<()>> {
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
    let Some((bytes, _end)) = pending.as_ref() else {
        return Poll::Ready(Err(unknown()));
    };
    if upload.queued > 0 && upload.queued + bytes.len() > MAX_QUEUED {
        upload.push_waker = Some(cx.waker().clone());
        return Poll::Pending;
    }
    let Some((bytes, end)) = pending.take() else {
        return Poll::Ready(Err(unknown()));
    };
    if !bytes.is_empty() {
        upload.queued += bytes.len();
        upload.chunks.push_back(bytes);
    }
    upload.ended |= end;
    wake(&mut upload.pull_waker);
    Poll::Ready(Ok(()))
}

fn poll_next(id: u32, cx: &mut Context<'_>) -> Poll<io::Result<Option<Vec<u8>>>> {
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
        upload.queued -= bytes.len();
        wake(&mut upload.push_waker);
        return Poll::Ready(Ok(Some(bytes)));
    }
    if upload.ended {
        map.remove(&id);
        return Poll::Ready(Ok(None));
    }
    upload.pull_waker = Some(cx.waker().clone());
    Poll::Pending
}

fn wake(waker: &mut Option<Waker>) {
    if let Some(waker) = waker.take() {
        waker.wake();
    }
}

fn poisoned() -> io::Error {
    io::Error::new(io::ErrorKind::Other, "rt-http fetch: upload queue poisoned")
}

fn unknown() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "rt-http fetch: unknown upload")
}

fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "rt-http fetch: upload cancelled",
    )
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "rt-http fetch: upload timed out")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    async fn push(id: u32, len: usize) -> io::Result<()> {
        push_upload(id, vec![0; len], false).await
    }

    #[tokio::test]
    async fn a_push_waits_while_the_queue_is_full() {
        register_upload(1);
        push(1, MAX_QUEUED).await.expect("first chunk");

        let blocked = tokio::time::timeout(Duration::from_millis(50), push(1, 1)).await;
        assert!(
            blocked.is_err(),
            "a full queue must push back on the producer"
        );

        let deadline = Instant::now() + Duration::from_secs(1);
        let chunk = next_upload(1, deadline)
            .await
            .expect("pull")
            .expect("chunk");
        assert_eq!(chunk.len(), MAX_QUEUED);
        push(1, 1).await.expect("room after the pull");
    }

    #[tokio::test]
    async fn cancel_wakes_a_blocked_push() {
        register_upload(2);
        push(2, MAX_QUEUED).await.expect("first chunk");
        let id = 2;
        let blocked = tokio::spawn(async move { push(id, 1).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel_upload(2);
        let result = blocked.await.expect("join");
        assert_eq!(
            result.expect_err("cancelled").kind(),
            io::ErrorKind::ConnectionAborted
        );
    }

    #[tokio::test]
    async fn a_push_before_register_is_unknown() {
        let error = push(91, 4).await.expect_err("unregistered upload");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[tokio::test]
    async fn a_push_after_the_body_ended_is_unknown() {
        register_upload(92);
        push_upload(92, Vec::new(), true).await.expect("end body");
        let deadline = Instant::now() + Duration::from_secs(1);
        let ended = next_upload(92, deadline).await.expect("pull");
        assert!(ended.is_none());
        let error = push(92, 4).await.expect_err("finished upload");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[tokio::test]
    async fn register_does_not_discard_a_chunk_queued_before_start() {
        register_upload(93);
        push_upload(93, b"first".to_vec(), false)
            .await
            .expect("push");
        register_upload(93);
        let deadline = Instant::now() + Duration::from_secs(1);
        let chunk = next_upload(93, deadline)
            .await
            .expect("pull")
            .expect("chunk");
        assert_eq!(chunk, b"first");
    }
}
