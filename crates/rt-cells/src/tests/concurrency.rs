use std::thread;
use std::time::Duration;

use super::{root, unique};
use crate::open;
use crate::options::OpenOptions;

#[test]
fn concurrent_commits_serialize_and_keep_both_writes() {
    let id = unique("concurrent");
    let state = root("concurrent");
    let first = open(id.clone(), OpenOptions::at(&state)).unwrap();
    let second = first.clone();
    let count = 32usize;

    let left = thread::spawn(move || {
        let mut seqs = Vec::new();
        for index in 0..count {
            let key = format!("a:{index}");
            first.put(key.as_bytes(), b"A").unwrap();
            seqs.push(first.commit().unwrap().seq);
        }
        seqs
    });
    let right = thread::spawn(move || {
        let mut seqs = Vec::new();
        for index in 0..count {
            let key = format!("b:{index}");
            second.put(key.as_bytes(), b"B").unwrap();
            seqs.push(second.commit().unwrap().seq);
        }
        seqs
    });
    let mut left = left.join().unwrap();
    let mut right = right.join().unwrap();
    let cell = open(id, OpenOptions::at(&state)).unwrap();

    assert_eq!(cell.seq(), 2 * count as u64);
    assert_eq!(cell.cv(), 2 * count as u64);
    assert_eq!(cell.scan(b"").unwrap().len(), 2 * count);
    left.sort_unstable();
    right.sort_unstable();
    assert!(left.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(right.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn eviction_during_commits_does_not_resurrect_state() {
    let id = unique("evict-race");
    let state = root("evict-race");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    let worker = cell.clone();
    let handle = thread::spawn(move || {
        let mut done = Vec::new();
        for index in 0..500 {
            let key = format!("k{index}");
            if worker.put(key.as_bytes(), b"v").is_err() {
                break;
            }
            match worker.commit() {
                Ok(commit) => done.push((key, commit.seq, commit.cv)),
                Err(error) => {
                    assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
                    break;
                }
            }
        }
        done
    });
    thread::sleep(Duration::from_millis(2));
    cell.evict().unwrap();
    let done = handle.join().unwrap();

    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    for (key, _, _) in &done {
        assert_eq!(reopened.get(key.as_bytes()).unwrap(), Some(b"v".to_vec()));
    }
    let last = done
        .last()
        .map(|(_, seq, cv)| (*seq, *cv))
        .unwrap_or((0, 0));
    assert_eq!((reopened.seq(), reopened.cv()), last);
    assert!(done
        .windows(2)
        .all(|pair| pair[0].1 < pair[1].1 && pair[0].2 < pair[1].2));
}
