//! Integration tests for `rt-io`.
//!
//! Every test drives a real `rt-ring` reactor inside a Tokio runtime (the ring
//! registers its fd with the runtime's IO driver). Nothing is mocked. Payloads
//! are asserted *by reference* — `&reactor.arena(r.arena)[r.offset..r.offset+r.len]`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rt_io::{
    read_dir, read_file, read_file_to_vec, slice, stat, write_file, write_file_bytes, EnvSignal,
    FileSignal, FileType, READ_SLOT,
};
use rt_ring::Reactor;
use rt_signals::{Signals, Source, Update};

/// Run a future in a Tokio runtime with IO + time enabled.
fn run<F: Future>(f: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime");
    rt.block_on(f)
}

/// A unique path under the system temp dir. The parent directory is not
/// created; callers create files as needed.
fn temp_path(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut p = std::env::temp_dir();
    p.push(format!("jsrex-io-{}-{}-{}", std::process::id(), tag, nanos));
    p
}

/// A unique subdirectory under the system temp dir (created).
fn temp_dir(tag: &str) -> PathBuf {
    let d = temp_path(tag);
    std::fs::create_dir_all(&d).expect("create temp dir");
    d
}

const DEADLINE: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// File ops on the ring
// ---------------------------------------------------------------------------

#[test]
fn read_write_stat_a_temp_file() {
    run(async {
        let reactor = Reactor::new(64).expect("reactor");
        let path = temp_path("rw");
        let contents = b"jsrex rt-io: zero-copy ring file ops\n";

        std::fs::write(&path, contents).expect("seed");

        // read_file: zero-copy, asserted by reference.
        let r = read_file(&reactor, &path).await.expect("read_file");
        assert_eq!(slice(&reactor, r), contents, "bytes land in the arena");
        assert_eq!(r.len as usize, contents.len());

        // write_file from the arena ref: round-trips without a copy in.
        let dst = temp_path("rw-dst");
        write_file(&reactor, &dst, r).await.expect("write_file");
        assert_eq!(std::fs::read(&dst).expect("std read dst"), contents);

        // stat: decode the arena ref.
        let sref = stat(&reactor, &path).await.expect("stat");
        let st = rt_io::Stat::from_ref(&reactor, sref).expect("decode statx");
        assert!(st.is_file());
        assert_eq!(st.size, contents.len() as u64);
        assert_eq!(st.nlink, 1);

        reactor.release(sref);
        reactor.release(r);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&dst);
    });
}

#[test]
fn concurrent_stats_do_not_exhaust_the_slot_pool() {
    run(async {
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let path = temp_path("stat-burst");
        std::fs::write(&path, b"x").expect("seed");
        let mut tasks = Vec::new();
        for _ in 0..64 {
            let reactor = Arc::clone(&reactor);
            let path = path.clone();
            tasks.push(tokio::spawn(async move {
                let r = stat(&reactor, &path).await?;
                let st = rt_io::Stat::from_ref(&reactor, r)?;
                reactor.release(r);
                Ok::<_, std::io::Error>(st.size)
            }));
        }
        for task in tasks {
            let size = task
                .await
                .expect("join")
                .expect("a concurrent stat must not fail");
            assert_eq!(size, 1);
        }
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn read_file_returns_whole_file_larger_than_a_slot() {
    run(async {
        let reactor = Reactor::new(64).expect("reactor");
        let path = temp_path("big");
        // Several slots' worth, with a size that is not a slot multiple.
        let mut big = vec![0u8; READ_SLOT * 3 + 12345];
        for (i, b) in big.iter_mut().enumerate() {
            *b = (i & 0xff) as u8;
        }
        std::fs::write(&path, &big).expect("seed big");

        // read_file must return the WHOLE file, by reference, not one slot.
        let r = read_file(&reactor, &path).await.expect("read_file big");
        assert_eq!(r.len as usize, big.len(), "no truncation");
        assert_eq!(slice(&reactor, r), &big[..]);
        reactor.release(r);

        // A second large read of a different size reuses the growable arena.
        let path2 = temp_path("big2");
        let big2 = vec![0x7eu8; READ_SLOT * 2 + 1];
        std::fs::write(&path2, &big2).expect("seed big2");
        let r2 = read_file(&reactor, &path2).await.expect("read_file big2");
        assert_eq!(slice(&reactor, r2), &big2[..]);
        reactor.release(r2);

        // The owned-bytes helper still works too.
        let got = read_file_to_vec(&reactor, &path).await.expect("fallback");
        assert_eq!(got, big);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&path2);
    });
}

#[test]
fn write_file_bytes_round_trips_a_full_large_file() {
    run(async {
        let reactor = Reactor::new(64).expect("reactor");
        let path = temp_path("writebig");
        let mut data = vec![0u8; READ_SLOT * 5 + 777];
        for (i, b) in data.iter_mut().enumerate() {
            *b = ((i * 31) & 0xff) as u8;
        }

        write_file_bytes(&reactor, &path, &data)
            .await
            .expect("write_file_bytes");
        assert_eq!(std::fs::metadata(&path).unwrap().len() as usize, data.len());
        assert_eq!(std::fs::read(&path).unwrap(), data);

        // And it reads back whole through the ring.
        let r = read_file(&reactor, &path).await.expect("read back");
        assert_eq!(slice(&reactor, r), &data[..]);
        reactor.release(r);

        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn read_file_of_missing_path_errors() {
    run(async {
        let reactor = Reactor::new(64).expect("reactor");
        let path = temp_path("missing");
        let err = read_file(&reactor, &path).await.expect_err("must fail");
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    });
}

#[test]
fn read_file_refs_are_owned_and_releasable() {
    run(async {
        let reactor = Reactor::new(64).expect("reactor");
        let a = temp_path("a");
        let b = temp_path("b");
        std::fs::write(&a, b"aaa").unwrap();
        std::fs::write(&b, b"bbbbbb").unwrap();

        // Two refs outstanding at once never alias: each read owns its lease.
        let ra = read_file(&reactor, &a).await.unwrap();
        let rb = read_file(&reactor, &b).await.unwrap();
        assert_ne!(
            (ra.arena, ra.offset),
            (rb.arena, rb.offset),
            "disjoint leases"
        );
        assert_eq!(slice(&reactor, ra), b"aaa");
        assert_eq!(slice(&reactor, rb), b"bbbbbb");

        reactor.release(ra);
        reactor.release(rb);
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);
    });
}

#[test]
fn concurrent_large_reads_do_not_alias() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let two_mib = 2 * READ_SLOT;
        let a = temp_path("big-a");
        let b = temp_path("big-b");
        let first: Vec<u8> = (0..two_mib).map(|i| (i % 251) as u8).collect();
        let second: Vec<u8> = (0..two_mib).map(|i| (i % 239) as u8).collect();
        std::fs::write(&a, &first).expect("seed a");
        std::fs::write(&b, &second).expect("seed b");

        let (ra, rb) = tokio::join!(read_file(&reactor, &a), read_file(&reactor, &b));
        let ra = ra.expect("read a");
        let rb = rb.expect("read b");
        assert_ne!(
            (ra.arena, ra.offset),
            (rb.arena, rb.offset),
            "concurrent 2 MiB reads must not share an arena slot"
        );
        assert_eq!(slice(&reactor, ra), &first[..]);
        assert_eq!(slice(&reactor, rb), &second[..]);

        reactor.release(ra);
        reactor.release(rb);
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);
    });
}

#[test]
fn read_dir_lists_entries_sorted() {
    run(async {
        let dir = temp_dir("dir");
        std::fs::write(dir.join("b.txt"), b"b").unwrap();
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();

        let entries = read_dir(&dir).expect("read_dir");
        let names: Vec<String> = entries
            .iter()
            .map(|e| e.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.txt", "b.txt", "sub"]);
        assert_eq!(entries[0].file_type, Some(FileType::File));
        assert_eq!(entries[2].file_type, Some(FileType::Dir));

        let _ = std::fs::remove_dir_all(&dir);
    });
}

// ---------------------------------------------------------------------------
// fileSignal
// ---------------------------------------------------------------------------

/// Drive `fs` one tick at a time until the cell produces at least one update,
/// returning that tick's drained batch.
async fn pump_until_update(
    reactor: &Reactor,
    fs: &mut FileSignal,
    signals: &mut Signals,
) -> Vec<Update> {
    let deadline = Instant::now() + DEADLINE;
    loop {
        assert!(
            Instant::now() < deadline,
            "fileSignal produced no update before deadline"
        );
        reactor.wait(Duration::from_millis(50)).await.expect("wait");
        fs.poll(signals);
        let ups = signals.drain();
        if !ups.is_empty() {
            return ups;
        }
    }
}

fn contents<'a>(reactor: &'a Reactor, fs: &FileSignal, signals: &Signals) -> Option<&'a [u8]> {
    fs.contents(signals).map(|r| slice(reactor, r))
}

#[test]
fn file_signal_loads_initially_then_refires_and_coalesces() {
    run(async {
        let path = temp_path("watch");
        std::fs::write(&path, b"v0").expect("seed");
        std::thread::sleep(Duration::from_millis(20));

        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut fs = FileSignal::new(reactor.clone(), &mut signals, &path).expect("file_signal");

        let initial = pump_until_update(&reactor, &mut fs, &mut signals).await;
        assert_eq!(initial.len(), 1, "initial load is a single update");
        let first_ref = fs.contents(&signals).expect("contents after load");
        assert_eq!(contents(&reactor, &fs, &signals), Some(&b"v0"[..]));

        // A burst of modifications coalesces into exactly one update.
        for i in 1..=4 {
            std::fs::write(&path, format!("v{i}")).expect("write");
        }
        let burst = pump_until_update(&reactor, &mut fs, &mut signals).await;
        assert_eq!(
            burst.len(),
            1,
            "burst coalesces to one update, got {burst:?}"
        );
        let second_ref = fs.contents(&signals).expect("contents after burst");
        assert_ne!(first_ref, second_ref, "a re-read yields a new BufRef");
        assert_eq!(contents(&reactor, &fs, &signals), Some(&b"v4"[..]));

        // A further change fires again.
        std::fs::write(&path, b"v5").expect("write");
        let again = pump_until_update(&reactor, &mut fs, &mut signals).await;
        assert_eq!(again.len(), 1);
        assert_eq!(contents(&reactor, &fs, &signals), Some(&b"v5"[..]));

        fs.close();
        assert!(fs.is_closed());
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn file_signal_refires_when_replaced_by_rename() {
    run(async {
        let path = temp_path("replace");
        std::fs::write(&path, b"old").expect("seed");
        std::thread::sleep(Duration::from_millis(20));

        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut fs = FileSignal::new(reactor.clone(), &mut signals, &path).expect("file_signal");
        pump_until_update(&reactor, &mut fs, &mut signals).await;
        assert_eq!(contents(&reactor, &fs, &signals), Some(&b"old"[..]));

        // Atomic replace: a new inode is renamed over the path. The file watch
        // (old inode) sees the move; the directory watch sees the move-in.
        let tmp = temp_path("replace-new");
        std::fs::write(&tmp, b"new").expect("write new");
        std::fs::rename(&tmp, &path).expect("rename over");

        let ups = pump_until_update(&reactor, &mut fs, &mut signals).await;
        assert!(!ups.is_empty());
        assert_eq!(contents(&reactor, &fs, &signals), Some(&b"new"[..]));

        fs.close();
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn watch_read_parks_instead_of_busy_looping() {
    run(async {
        // A private directory: the parent-directory watch then sees no churn
        // from sibling tests, so an immediate `wait` return can only mean the
        // ring read failed to park.
        let dir = temp_dir("park");
        let path = dir.join("watched");
        std::fs::write(&path, b"x").expect("seed");
        std::thread::sleep(Duration::from_millis(20));

        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut fs = FileSignal::new(reactor.clone(), &mut signals, &path).expect("watch");
        pump_until_update(&reactor, &mut fs, &mut signals).await;

        // With the watch armed and nothing changing, `wait` must actually
        // block. If the ring read completed with -EAGAIN immediately, the tick
        // loop would spin at 100% CPU, returning from `wait` near-instantly
        // every iteration. A single delayed filesystem event may legitimately
        // wake one wait, so count immediate returns across a window.
        let start = Instant::now();
        let mut immediate = 0u32;
        let mut iters = 0u32;
        while start.elapsed() < Duration::from_millis(200) {
            let t = Instant::now();
            reactor.wait(Duration::from_millis(20)).await.expect("wait");
            iters += 1;
            if t.elapsed() < Duration::from_millis(1) {
                immediate += 1;
            }
            fs.poll(&mut signals);
            signals.drain();
        }
        assert!(
            immediate <= 2,
            "wait returned immediately {immediate}/{iters} times => busy loop"
        );

        fs.close();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

// ---------------------------------------------------------------------------
// envSignal
// ---------------------------------------------------------------------------

#[test]
fn env_signal_reports_a_value() {
    let key = format!("JSREX_IO_TEST_ENV_{}", std::process::id());

    std::env::set_var(&key, "one");
    let mut signals = Signals::new();
    let mut env = EnvSignal::new(&mut signals, key.as_str());
    assert_eq!(
        env.value(&signals),
        Some(&std::ffi::OsString::from("one")),
        "seeded from the current environment"
    );

    assert!(!env.refresh(&mut signals));
    assert!(signals.drain().is_empty());

    std::env::set_var(&key, "two");
    assert!(env.refresh(&mut signals));
    assert_eq!(signals.drain().len(), 1);
    assert_eq!(env.value(&signals), Some(&std::ffi::OsString::from("two")));

    std::env::remove_var(&key);
    assert!(env.refresh(&mut signals));
    assert_eq!(signals.drain().len(), 1);
    assert_eq!(env.value(&signals), None);
}
