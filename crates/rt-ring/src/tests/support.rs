use std::ffi::CString;
use std::future::Future;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::{ArenaId, BufRef, Completion, FdRef, Op, OpId, Reactor};

pub(crate) fn run<F: Future>(f: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime");
    rt.block_on(f)
}

pub(crate) fn temp_path(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut p = std::env::temp_dir();
    p.push(format!(
        "jsrex-ring-{}-{}-{}-{}",
        std::process::id(),
        tag,
        nanos,
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    p
}

pub(crate) async fn wait_all(r: &Reactor, ids: &[OpId]) -> Vec<Completion> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got: Vec<Completion> = Vec::new();
    loop {
        let mut out = Vec::new();
        r.drain(&mut out);
        for c in out {
            if ids.contains(&c.op) {
                got.push(c);
            }
        }
        if ids.iter().all(|id| got.iter().any(|c| c.op == *id)) {
            return got;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {ids:?}");
        let remaining = deadline.saturating_duration_since(Instant::now());
        r.wait(remaining.min(Duration::from_millis(200)))
            .await
            .expect("wait");
    }
}

pub(crate) async fn wait_one(r: &Reactor, id: OpId) -> Completion {
    wait_all(r, &[id]).await.into_iter().next().unwrap()
}

/// Read a temp file into arena slot 0 and return its `BufRef`.
pub(crate) async fn load_file_into_arena(r: &Reactor, arena: ArenaId, contents: &[u8]) -> BufRef {
    let path = temp_path("src");
    std::fs::write(&path, contents).expect("write src");
    let cpath = CString::new(path.as_os_str().as_encoded_bytes()).expect("cstring");
    let open = r
        .submit(Op::OpenAt {
            dirfd: libc::AT_FDCWD,
            path: cpath,
            flags: libc::O_RDONLY,
            mode: 0,
        })
        .expect("openat");
    let open = wait_one(r, open).await;
    assert!(open.result >= 0, "openat failed: {}", open.result);

    let id = r
        .submit_read_into(FdRef::raw(open.result), arena, 0, contents.len() as u32, 0)
        .expect("read_into");
    let _ = wait_one(r, id).await;
    let refs = r.take_refs(id);
    assert_eq!(refs.len(), 1, "read should yield exactly one ref");
    let buf = refs[0];
    assert_eq!(
        &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize],
        contents
    );
    let _ = std::fs::remove_file(&path);
    buf
}
