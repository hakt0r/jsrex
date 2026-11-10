//! A frame published by another **process** arrives as one shared block.
//!
//! The parent subscribes, then re-executes this test binary with `--exact` to run
//! the child branch, which joins the same segment and publishes. Both processes
//! map the same POSIX shared-memory object, so the payload is never copied.

use std::process::Command;
use std::time::{Duration, Instant};

use rt_bus::{drain, join, leave, publish, subscribe, Frame};

const BUS: &str = "rt-bus-cross";
const TOPIC: &str = "cross-topic";

/// The child branch: runs only when the parent sets `RT_BUS_CHILD`.
#[test]
fn cross_process_child() {
    let Ok(size) = std::env::var("RT_BUS_CHILD") else {
        return;
    };
    let size: usize = size.parse().expect("payload size");
    let name = std::env::var("RT_BUS_NAME").expect("bus name");
    rt_bus::open(&name).expect("the child joins the segment");
    let id = join().expect("the child joins the bus");
    let payload: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    assert_eq!(publish(TOPIC, &payload), 1, "the parent is listening");
    leave(id);
}

#[test]
fn a_frame_crosses_processes_without_a_copy() {
    let _ = rt_bus::remove(BUS);
    rt_bus::open(BUS).expect("the parent joins the segment");
    let id = join().expect("the parent joins the bus");
    subscribe(id, TOPIC).expect("the parent subscribes");

    let status = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", "cross_process_child", "--nocapture"])
        .env("RT_BUS_CHILD", "200000")
        .env("RT_BUS_NAME", BUS)
        .status()
        .expect("spawn the child");
    assert!(status.success(), "the child published and left cleanly");

    let frame = wait_for_arrival(id);
    let segment = rt_bus::segment().expect("the parent still maps the segment");
    let mut got = vec![0u8; frame.len as usize];
    // SAFETY: the parent holds `frame`, so the range is a live block inside the
    // mapping; the copy completes before the release below.
    unsafe {
        std::ptr::copy_nonoverlapping(
            segment.base().add(frame.offset as usize),
            got.as_mut_ptr(),
            got.len(),
        )
    };
    let expected: Vec<u8> = (0..200_000usize).map(|i| (i % 251) as u8).collect();
    assert_eq!(got, expected, "the child's bytes, read from shared memory");
    rt_bus::release(id, frame);
    leave(id);
    let _ = rt_bus::remove(BUS);
}

fn wait_for_arrival(id: rt_bus::MemberId) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let arrivals = drain(id);
        if let Some((_, frame)) = arrivals.first() {
            return *frame;
        }
        assert!(Instant::now() < deadline, "no frame arrived from the child");
        std::thread::sleep(Duration::from_millis(2));
    }
}
