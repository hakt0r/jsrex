use std::io;
use std::time::Duration;

use super::unique;
use crate::open;
use crate::options::OpenOptions;
use crate::watch::Next;

#[tokio::test]
async fn next_waits_for_a_commit_without_polling() {
    let cell = open(unique("wake"), OpenOptions::memory()).unwrap();
    let watch = cell.watch(b"").unwrap();

    let quiet = tokio::time::timeout(Duration::from_millis(50), watch.next(0)).await;
    assert!(quiet.is_err());

    let writer = cell.clone();
    let commit = tokio::task::spawn_blocking(move || {
        writer.put(b"k", b"v").unwrap();
        writer.commit().unwrap()
    })
    .await
    .unwrap();

    let next = tokio::time::timeout(Duration::from_secs(2), watch.next(0))
        .await
        .unwrap()
        .unwrap();
    match next {
        Next::Commit(seen) => assert_eq!((seen.seq, seen.cv), (commit.seq, commit.cv)),
        gap => panic!("expected a commit, got {gap:?}"),
    }
}

#[tokio::test]
async fn closing_a_watch_wakes_and_frees_a_parked_next() {
    let cell = open(unique("cancel"), OpenOptions::memory()).unwrap();
    let watch = cell.watch(b"").unwrap();
    let closer = watch.clone();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        closer.close();
    });

    let error = tokio::time::timeout(Duration::from_secs(2), watch.next(0))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    canceller.await.unwrap();
}

#[tokio::test]
async fn a_slow_watcher_gets_a_gap_after_history_overrun() {
    let options = OpenOptions {
        history_limit: 2,
        ..OpenOptions::memory()
    };
    let cell = open(unique("gap"), options).unwrap();
    let watch = cell.watch(b"").unwrap();
    for index in 0..3u8 {
        cell.put(&[b'k', index], b"v").unwrap();
        cell.commit().unwrap();
    }

    match watch.next(0).await.unwrap() {
        Next::Gap { from, to, cv } => assert_eq!((from, to, cv), (1, 1, 3)),
        gap => panic!("expected a gap, got {gap:?}"),
    }
    assert_eq!(next_seq(watch.next(1).await.unwrap()), 2);
    assert_eq!(next_seq(watch.next(2).await.unwrap()), 3);
}

#[tokio::test]
async fn two_handles_observe_the_same_cv() {
    let id = unique("shared-cv");
    let first = open(id.clone(), OpenOptions::memory()).unwrap();
    let second = open(id, OpenOptions::memory()).unwrap();
    let watch = second.watch(b"").unwrap();

    first.put(b"k", b"v").unwrap();
    let commit = first.commit().unwrap();
    match watch.next(0).await.unwrap() {
        Next::Commit(seen) => assert_eq!(seen.cv, commit.cv),
        gap => panic!("expected a commit, got {gap:?}"),
    }
    assert_eq!(first.cv(), second.cv());
}

fn next_seq(next: Next) -> u64 {
    match next {
        Next::Commit(commit) => commit.seq,
        gap => panic!("expected a commit, got {gap:?}"),
    }
}
