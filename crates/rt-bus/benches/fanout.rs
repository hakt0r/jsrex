//! Fan-out benchmark: one publish, N subscribers, one block.
//!
//! Correctness is asserted on every round — all subscribers must receive the
//! *same* frame offset, which is what "zero copy" means here — so the numbers
//! below include the check that the claim holds.
//!
//! Run with `cargo bench -p rt-bus --bench fanout`.

use std::time::Instant;

use rt_bus::{drain, join, leave, publish, release, subscribe};

const SUBSCRIBERS: usize = 8;
const TOPIC: &str = "bench";
const BUS: &str = "rt-bus-bench";

fn main() {
    rt_bus::open(BUS).expect("the bench bus opens");
    let members: Vec<_> = (0..SUBSCRIBERS).map(|_| join().expect("join")).collect();
    for member in &members {
        subscribe(*member, TOPIC).expect("subscribe");
    }

    println!("rt-bus fanout: {SUBSCRIBERS} subscribers, 1 copy per publish");
    println!(
        "{:>9} {:>10} {:>13} {:>15} {:>14}",
        "payload", "rounds", "ns/publish", "payload MiB/s", "fan-out MiB/s"
    );

    for (bytes, rounds) in [
        (1024usize, 50_000usize),
        (65_536, 20_000),
        (1_048_576, 2_000),
    ] {
        let payload = vec![0xab; bytes];
        measure(&members, &payload, rounds);
    }

    for member in members {
        leave(member);
    }
}

fn measure(members: &[rt_bus::MemberId], payload: &[u8], rounds: usize) {
    for _ in 0..rounds / 10 + 1 {
        deliver_one(members, payload);
    }
    let start = Instant::now();
    for _ in 0..rounds {
        deliver_one(members, payload);
    }
    let elapsed = start.elapsed().as_secs_f64();
    let per_publish = elapsed / rounds as f64 * 1e9;
    let moved = payload.len() as f64 / (1024.0 * 1024.0) * rounds as f64;
    println!(
        "{:>9} {:>10} {:>13.0} {:>15.1} {:>14.1}",
        format_size(payload.len()),
        rounds,
        per_publish,
        moved / elapsed,
        moved * members.len() as f64 / elapsed,
    );
}

fn deliver_one(members: &[rt_bus::MemberId], payload: &[u8]) {
    assert_eq!(
        publish(TOPIC, payload),
        members.len(),
        "every subscriber reached"
    );
    let mut shared = None;
    for member in members {
        let arrivals = drain(*member);
        assert_eq!(arrivals.len(), 1, "one frame per subscriber");
        let (_, frame) = arrivals[0];
        match shared {
            None => shared = Some(frame.offset),
            Some(first) => assert_eq!(first, frame.offset, "all subscribers share one block"),
        }
        release(*member, frame);
    }
}

fn format_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{} MiB", bytes / (1024 * 1024))
    } else {
        format!("{} KiB", bytes / 1024)
    }
}
