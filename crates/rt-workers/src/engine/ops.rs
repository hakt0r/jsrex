//! The parent-side ops: post, drain, terminate, shutdown, wait.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

use deno_core::serde_json::Value;
use deno_core::{op2, OpState};

use super::bridge::{join_error, message_from_value, post_error, value_from_message, JsValue};
use super::port::take_port_messages;
use super::state::Workers;

/// `op_worker_post` — post a message to a worker.
#[op2]
#[serde]
pub(crate) fn op_worker_post(
    state: &mut OpState,
    id: u32,
    #[serde] value: JsValue,
) -> Result<(), io::Error> {
    let workers = state.borrow::<Workers>();
    workers
        .host
        .post(id as u64, message_from_value(value))
        .map_err(post_error)
}

/// `op_worker_drain` — the once-per-tick reap of every worker and `parentPort`
/// into the runtime's cells. Returns how many messages were reaped.
#[op2(fast)]
pub(crate) fn op_worker_drain(state: &mut OpState) -> u32 {
    let reports = state.borrow_mut::<Workers>().host.poll();
    let mut received = 0;

    for report in reports {
        if !report.messages.is_empty() {
            received += report.messages.len();
            let values = report.messages.into_iter().map(message_value).collect();
            rt_core::set_cell(state, report.messages_cell, Value::Array(values));
        }
        if report.state_changed {
            rt_core::set_cell(state, report.state_cell, u32::from(report.state.as_u8()));
        }
    }

    if let Some((cell, messages)) = take_port_messages(state) {
        let values = messages.into_iter().map(message_value).collect();
        rt_core::set_cell(state, cell, Value::Array(values));
    }

    received as u32
}

fn message_value(message: crate::Message) -> Value {
    value_from_message(message).0
}

/// `op_worker_terminate` — ask a worker to stop without joining it.
#[op2(fast)]
pub(crate) fn op_worker_terminate(state: &mut OpState, id: u32) {
    let workers = state.borrow::<Workers>();
    if let Some(worker) = workers.host.worker(id as u64) {
        worker.request_stop();
    }
}

/// `op_worker_shutdown` — stop a worker and join its thread.
///
/// Joins, so a worker body that never returns blocks this op. A worker that ran
/// a module to completion (the common case) joins promptly.
#[op2]
pub(crate) async fn op_worker_shutdown(
    state: Rc<RefCell<OpState>>,
    id: u32,
) -> Result<(), io::Error> {
    let mut state = state.borrow_mut();
    state
        .borrow_mut::<Workers>()
        .host
        .shutdown(id as u64)
        .map_err(join_error)
}

/// `op_worker_wait` — await a worker's clean exit, up to a bounded grace period.
///
/// Returns whether the worker is terminated. Bounded so a worker that never
/// returns cannot wedge the caller forever.
#[op2]
pub(crate) async fn op_worker_wait(state: Rc<RefCell<OpState>>, id: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let running = {
            let state = state.borrow();
            state.borrow::<Workers>().host.is_running(id as u64)
        };
        if !running {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
