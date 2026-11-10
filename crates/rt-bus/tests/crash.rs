//! A process that dies holding frames must not strand them.
//!
//! The child joins, publishes into its own inbox and exits without draining or
//! leaving. The parent's join must reap the dead member and return every block
//! to the pool — and the bus must still deliver afterwards.

use std::process::Command;
use std::time::{Duration, Instant};

use rt_bus::{drain, join, leave, publish, stats, subscribe};

const BUS: &str = "rt-bus-crash";
const TOPIC: &str = "crash-topic";

/// The child branch: runs only when the parent sets `RT_BUS_CRASH`.
#[test]
fn crash_child() {
    let Ok(count) = std::env::var("RT_BUS_CRASH") else {
        return;
    };
    let count: usize = count.parse().expect("frame count");
    let name = std::env::var("RT_BUS_NAME").expect("bus name");
    rt_bus::open(&name).expect("the child joins the segment");
    let id = join().expect("the child joins the bus");
    subscribe(id, TOPIC).expect("the child subscribes");
    for index in 0..count {
        let payload = [index as u8; 32];
        assert_eq!(
            publish(TOPIC, &payload),
            1,
            "the child receives its own frame"
        );
    }
    // No drain, no leave: the parent has to reap this member.
    std::process::exit(0);
}

#[test]
fn a_crashed_process_is_reaped_and_its_blocks_reused() {
    let _ = rt_bus::remove(BUS);
    rt_bus::open(BUS).expect("the parent joins the segment");
    let before = stats().expect("the bus is open").2;

    let status = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", "crash_child", "--nocapture"])
        .env("RT_BUS_CRASH", "40")
        .env("RT_BUS_NAME", BUS)
        .status()
        .expect("spawn the child");
    assert!(status.success(), "the child published and died cleanly");
    assert_eq!(
        stats().expect("open").2,
        before - 40,
        "the dead child still holds its frames"
    );

    let id = join().expect("the parent joins");
    assert_eq!(
        stats().expect("open").2,
        before,
        "reaping the dead member returned every block"
    );

    subscribe(id, TOPIC).expect("the parent subscribes");
    assert_eq!(publish(TOPIC, b"after-crash"), 1);
    let arrivals = wait_for_one(id);
    assert_eq!(arrivals, 1, "the bus still delivers after a peer crashes");
    drain(id);
    assert_eq!(
        stats().expect("open").2,
        before,
        "the live frame is released"
    );
    leave(id);
    let _ = rt_bus::remove(BUS);
}

fn wait_for_one(id: rt_bus::MemberId) -> usize {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let arrived = drain(id).len();
        if arrived > 0 {
            return arrived;
        }
        assert!(Instant::now() < deadline, "the bus stopped delivering");
        std::thread::sleep(Duration::from_millis(2));
    }
}
