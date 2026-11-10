//! Delivery and lifetime rules, engine-free, over one shared segment.
//!
//! Every test shares the process-wide segment, so they serialize on one lock and
//! read block counts as deltas.

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use rt_bus::{
    alloc_owned, drain, join, leave, publish, release, release_owned, subscribe, unsubscribe,
    Frame, MAX_PAYLOAD,
};

const BUS: &str = "rt-bus-test";

fn serial() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let guard = LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    rt_bus::open(BUS).expect("the test bus opens");
    let _ = rt_bus::remove(BUS);
    guard
}

fn free_blocks() -> usize {
    rt_bus::stats().expect("the bus is open").2
}

fn read(frame: Frame) -> Vec<u8> {
    let segment = rt_bus::segment().expect("the bus is open");
    let mut bytes = vec![0u8; frame.len as usize];
    // SAFETY: `frame` is a live block this member holds, so the range is inside
    // the mapped segment; the copy does not outlive the release below.
    unsafe {
        std::ptr::copy_nonoverlapping(
            segment.base().add(frame.offset as usize),
            bytes.as_mut_ptr(),
            bytes.len(),
        )
    };
    bytes
}

#[test]
fn an_owned_write_releases_the_previous_frame() {
    let _guard = serial();
    let before = free_blocks();

    let first = alloc_owned(b"one").expect("first frame");
    assert_eq!(read(first), b"one");
    assert_eq!(free_blocks(), before - 1);

    let second = alloc_owned(b"two").expect("second frame");
    assert_eq!(free_blocks(), before - 2);

    release_owned(first);
    assert_eq!(
        free_blocks(),
        before - 1,
        "the superseded write returns its block"
    );
    assert_eq!(read(second), b"two", "the current write is untouched");

    release_owned(second);
    assert_eq!(free_blocks(), before, "the current write is released last");
}

#[test]
fn an_oversized_owned_payload_is_rejected() {
    let _guard = serial();
    let before = free_blocks();
    let payload = vec![7u8; MAX_PAYLOAD + 1];

    assert!(alloc_owned(&payload).is_err());
    assert_eq!(
        free_blocks(),
        before,
        "no block is taken for an oversized write"
    );
}

#[test]
fn publish_without_subscribers_copies_nothing() {
    let _guard = serial();
    let before = free_blocks();
    assert_eq!(publish("quiet-topic", b"nobody"), 0);
    assert_eq!(free_blocks(), before, "no subscriber, no block");
}

#[test]
fn fan_out_shares_one_block_until_the_last_release() {
    let _guard = serial();
    let a = join().expect("a joins");
    let b = join().expect("b joins");
    subscribe(a, "news").expect("a subscribes");
    subscribe(b, "news").expect("b subscribes");
    let before = free_blocks();

    assert_eq!(publish("news", b"hello bus"), 2, "both inboxes reached");
    assert_eq!(free_blocks(), before - 1, "one copy for two subscribers");

    let a_arrivals = drain(a);
    assert_eq!(a_arrivals.len(), 1);
    let (topic, frame) = a_arrivals[0].clone();
    assert_eq!(topic, "news");
    assert_eq!(read(frame), b"hello bus");
    assert!(release(a, frame), "a releases its view");
    assert_eq!(free_blocks(), before - 1, "b still holds the frame");

    let b_arrivals = drain(b);
    assert_eq!(b_arrivals.len(), 1);
    assert_eq!(b_arrivals[0].1, frame, "the same frame, not a copy");
    assert!(release(b, frame));
    assert_eq!(free_blocks(), before, "last holder returns the block");

    leave(a);
    leave(b);
}

#[test]
fn drain_releases_the_previous_tick() {
    let _guard = serial();
    let a = join().expect("joins");
    subscribe(a, "ticks").expect("subscribes");
    let before = free_blocks();

    publish("ticks", b"one");
    assert_eq!(drain(a).len(), 1);
    assert_eq!(free_blocks(), before - 1);

    publish("ticks", b"two");
    assert_eq!(drain(a).len(), 1);
    assert_eq!(
        free_blocks(),
        before - 1,
        "tick one released, tick two held"
    );

    drain(a);
    assert_eq!(
        free_blocks(),
        before,
        "an empty drain releases the last tick"
    );
    leave(a);
}

#[test]
fn a_repeated_release_is_a_no_op() {
    let _guard = serial();
    let a = join().expect("joins");
    subscribe(a, "once").expect("subscribes");
    let before = free_blocks();

    publish("once", b"x");
    let frame = drain(a)[0].1;
    assert!(release(a, frame));
    assert_eq!(free_blocks(), before);
    assert!(!release(a, frame), "a stale release must not free twice");
    assert_eq!(free_blocks(), before);
    leave(a);
}

#[test]
fn an_oversized_payload_is_dropped() {
    let _guard = serial();
    let a = join().expect("joins");
    subscribe(a, "huge").expect("subscribes");
    let (_, dropped_before, _) = rt_bus::stats().expect("open");

    let payload = vec![7u8; MAX_PAYLOAD + 1];
    assert_eq!(publish("huge", &payload), 0);
    let (_, dropped_after, _) = rt_bus::stats().expect("open");
    assert_eq!(dropped_after, dropped_before + 1, "the drop is counted");
    assert!(drain(a).is_empty());
    leave(a);
}

#[test]
fn leave_releases_everything_in_flight() {
    let _guard = serial();
    let a = join().expect("joins");
    subscribe(a, "leaving").expect("subscribes");
    let before = free_blocks();

    publish("leaving", b"unread");
    leave(a);
    assert_eq!(free_blocks(), before, "leave releases the undrained inbox");

    let b = join().expect("joins");
    subscribe(b, "leaving").expect("subscribes");
    publish("leaving", b"held");
    let frame = drain(b)[0].1;
    leave(b);
    assert_eq!(
        free_blocks(),
        before,
        "leave releases the drained frame too"
    );
    assert!(!release(b, frame), "a departed member cannot release");
}

#[test]
fn a_publisher_reaches_its_own_runtime() {
    let _guard = serial();
    let a = join().expect("joins");
    subscribe(a, "self").expect("subscribes");

    assert_eq!(publish("self", b"echo"), 1);
    let arrivals = drain(a);
    assert_eq!(arrivals.len(), 1);
    assert_eq!(arrivals[0].0, "self");
    assert_eq!(read(arrivals[0].1), b"echo");
    leave(a);
}

/// Two threads publish while one member drains: no frame is lost, duplicated or
/// leaked, and the shared lock keeps the rings consistent.
#[test]
fn concurrent_publishers_lose_nothing() {
    let _guard = serial();
    let id = join().expect("joins");
    subscribe(id, "stress").expect("subscribes");
    let before = free_blocks();
    let (_, dropped_before, _) = rt_bus::stats().expect("open");

    let publishers: Vec<_> = (0..2)
        .map(|lane| {
            std::thread::spawn(move || {
                for step in 0..100u8 {
                    let payload = [lane as u8, step];
                    publish("stress", &payload);
                }
            })
        })
        .collect();
    for publisher in publishers {
        publisher.join().expect("publisher thread");
    }

    let mut got = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while got < 200 && std::time::Instant::now() < deadline {
        got += drain(id).len();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(got, 200, "every published frame is delivered exactly once");
    let (_, dropped_after, _) = rt_bus::stats().expect("open");
    assert_eq!(dropped_after, dropped_before, "nothing was dropped");

    drain(id);
    assert_eq!(free_blocks(), before, "every block is back in the pool");
    leave(id);
}

/// A topic slot comes back once nobody subscribes and no frame names it, so a
/// process may cycle through far more names than the table holds.
#[test]
fn idle_topic_slots_are_reclaimed() {
    let _guard = serial();
    let a = join().expect("joins");
    for step in 0..300u32 {
        let topic = format!("churn-{step}");
        subscribe(a, &topic).expect("a free slot is reclaimed for a new name");
        unsubscribe(a, &topic).expect("unsubscribes");
    }
    subscribe(a, "churn-300").expect("the last name still fits");
    leave(a);
}

/// The whole point of size classes: a payload far past the old fixed slot, and
/// a tiny one, both round-trip byte-exact.
#[test]
fn payloads_of_any_size_are_framed() {
    let _guard = serial();
    let a = join().expect("joins");
    subscribe(a, "sizes").expect("subscribes");
    let before = free_blocks();

    let big: Vec<u8> = (0..300_000usize).map(|i| (i % 251) as u8).collect();
    assert_eq!(publish("sizes", &big), 1);
    let frame = drain(a)[0].1;
    assert_eq!(frame.len as usize, big.len());
    assert_eq!(read(frame), big, "the large payload is byte-exact");
    release(a, frame);
    assert_eq!(free_blocks(), before, "the large block is returned");

    publish("sizes", b"small");
    let frame = drain(a)[0].1;
    assert_eq!(read(frame), b"small");
    leave(a);
    assert_eq!(free_blocks(), before);
}
