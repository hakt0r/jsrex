//! Track H smoke: spawn a worker, round-trip a message, observe arrival as a
//! single signals update, and shut down cleanly (joining the thread).
//!
//! These run without `deno_core`: the worker body is a plain Rust function, so
//! the thread + channel + trait-hook layer is exercised end to end.

use std::thread;
use std::time::{Duration, Instant};

use rt_signals::{CellId, Signals, Update};
use rt_workers::{
    downcast_ref, Worker, WorkerBody, WorkerContext, WorkerError, WorkerHost, WorkerReport,
    WorkerSpec, WorkerState,
};

/// The simplest useful worker: echo every inbound message back to the parent.
fn echo(ctx: WorkerContext) {
    for message in ctx.inbound.iter() {
        let _ = ctx.outbound.send(message);
    }
}

/// A worker that waits until the parent asks it to stop, then exits.
fn observe_stop(ctx: WorkerContext) {
    while !ctx.is_stopping() {
        match ctx.recv_timeout(Duration::from_millis(5)) {
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn recv_one(worker: &Worker) -> rt_workers::Message {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(message) = worker.try_recv() {
            return message;
        }
        assert!(Instant::now() < deadline, "timed out waiting for a message");
        thread::sleep(Duration::from_millis(1));
    }
}

fn reap(signals: &mut Signals, reports: Vec<WorkerReport>) {
    for report in reports {
        if !report.messages.is_empty() {
            signals.set(report.messages_cell, report.messages.len() as u32);
        }
        if report.state_changed {
            signals.set(report.state_cell, u32::from(report.state.as_u8()));
        }
    }
}

fn wait_for_count(host: &mut WorkerHost, signals: &mut Signals, cell: CellId, count: u32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = 0;
    loop {
        let reports = host.poll();
        for report in &reports {
            if report.messages_cell == cell {
                seen += report.messages.len() as u32;
            }
        }
        reap(signals, reports);
        if seen >= count {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {count} arrivals"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn worker_round_trips_a_message() {
    let mut worker = Worker::spawn(WorkerSpec::script("echo", echo)).expect("spawn");
    assert_eq!(worker.state(), WorkerState::Running);
    assert_eq!(worker.name(), Some("echo"));

    worker.post(Box::new(7u32)).expect("post");
    let reply = recv_one(&worker);
    assert_eq!(downcast_ref::<u32>(&reply), Some(&7));

    // A second round trip keeps the channel ordering.
    worker.post(Box::new("hello")).expect("post");
    let reply = recv_one(&worker);
    assert_eq!(downcast_ref::<&str>(&reply), Some(&"hello"));

    worker.shutdown().expect("clean shutdown");
    assert_eq!(worker.state(), WorkerState::Terminated);
    assert!(
        worker.post(Box::new(1u8)).is_err(),
        "no posts after shutdown"
    );
}

#[test]
fn shutdown_joins_the_thread() {
    let mut worker = Worker::spawn(WorkerSpec::script("observe", observe_stop)).expect("spawn");
    worker.shutdown().expect("clean shutdown");
    assert!(worker.is_finished());
}

#[test]
fn arrival_is_delivered_as_one_batch_update() {
    let mut signals = Signals::new();
    let state_cell = signals.alloc(0u32);
    let messages_cell = signals.alloc(0u32);
    let mut host = WorkerHost::new();
    let id = host
        .spawn(WorkerSpec::script("echo", echo), state_cell, messages_cell)
        .expect("spawn");

    host.post(id, Box::new(10u32)).expect("post");
    wait_for_count(&mut host, &mut signals, messages_cell, 1);

    assert_eq!(
        signals.drain(),
        vec![Update {
            cell: messages_cell,
            version: 1
        }]
    );

    host.shutdown(id).expect("shutdown");
}

#[test]
fn a_second_message_bumps_the_version_again() {
    let mut signals = Signals::new();
    let state_cell = signals.alloc(0u32);
    let messages_cell = signals.alloc(0u32);
    let mut host = WorkerHost::new();
    let id = host
        .spawn(WorkerSpec::script("echo", echo), state_cell, messages_cell)
        .expect("spawn");

    host.post(id, Box::new(1u32)).expect("post");
    wait_for_count(&mut host, &mut signals, messages_cell, 1);
    assert_eq!(
        signals.drain(),
        vec![Update {
            cell: messages_cell,
            version: 1
        }]
    );

    host.post(id, Box::new(2u32)).expect("post");
    wait_for_count(&mut host, &mut signals, messages_cell, 1);
    assert_eq!(
        signals.drain(),
        vec![Update {
            cell: messages_cell,
            version: 2
        }],
        "each tick that brings mail bumps the version once"
    );

    host.shutdown(id).expect("shutdown");
}

#[test]
fn worker_state_transition_is_an_update() {
    let mut signals = Signals::new();
    let state_cell = signals.alloc(0u32);
    let messages_cell = signals.alloc(0u32);
    let mut host = WorkerHost::new();
    // A body that returns immediately: the worker terminates on its own.
    let id = host
        .spawn(
            WorkerSpec::new(|_ctx: WorkerContext| {}),
            state_cell,
            messages_cell,
        )
        .expect("spawn");

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        reap(&mut signals, host.poll());
        if !host.is_running(id) {
            break;
        }
        assert!(Instant::now() < deadline, "worker should have terminated");
        thread::sleep(Duration::from_millis(1));
    }

    let updates = signals.drain();
    assert!(
        updates.contains(&Update {
            cell: state_cell,
            version: 1
        }),
        "the terminated transition must be an update: {updates:?}"
    );

    host.shutdown(id)
        .expect("shutdown is idempotent after termination");
}

#[test]
fn shutdown_is_a_cascade_and_joins_every_thread() {
    let mut signals = Signals::new();
    let mut host = WorkerHost::new();
    for _ in 0..3 {
        let state_cell = signals.alloc(0u32);
        let messages_cell = signals.alloc(0u32);
        host.spawn(WorkerSpec::script("echo", echo), state_cell, messages_cell)
            .expect("spawn");
    }
    assert_eq!(host.len(), 3);
    host.shutdown_all();
    assert!(host.is_empty());
}

#[test]
fn panicking_body_reports_a_join_error() {
    let mut worker = Worker::spawn(WorkerSpec::new(|_ctx: WorkerContext| {
        panic!("worker body exploded");
    }))
    .expect("spawn");
    // Let the body run and panic.
    thread::sleep(Duration::from_millis(20));
    assert_eq!(worker.shutdown(), Err(WorkerError::Panicked));
}

#[test]
fn body_hook_is_object_safe_and_custom_types_work() {
    struct Countdown(u32);
    impl WorkerBody for Countdown {
        fn run(mut self: Box<Self>, ctx: WorkerContext) {
            while self.0 > 0 {
                self.0 -= 1;
                let _ = ctx.post(Box::new(self.0));
            }
        }
    }

    let mut worker = Worker::spawn(WorkerSpec::new(Countdown(3))).expect("spawn");
    for expected in [2u32, 1, 0] {
        let message = recv_one(&worker);
        assert_eq!(downcast_ref::<u32>(&message), Some(&expected));
    }
    worker.shutdown().expect("clean shutdown");
}
