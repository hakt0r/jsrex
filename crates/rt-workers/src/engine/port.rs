//! The worker-side surface: the `parentPort` channel endpoints and their ops.

use std::io;
use std::sync::mpsc::{Receiver, Sender};

use deno_core::serde_json::Value;
use deno_core::{op2, OpState};
use rt_signals::CellId;

use crate::Message;

use super::bridge::{message_from_value, not_a_worker, worker_error, JsValue};
use super::state::Workers;

/// The worker-side end of the message channels.
///
/// Holds exactly the two [`WorkerContext`](crate::WorkerContext) endpoints a
/// worker body needs to serve `parentPort`; the stop [`AbortSignal`] is not
/// needed here because the parent closes `inbound` to unblock a body.
pub(crate) struct WorkerPort {
    pub(crate) inbound: Receiver<Message>,
    pub(crate) outbound: Sender<Message>,
}

/// `op_worker_post_to_parent` — send a message to the parent thread.
#[op2]
#[serde]
pub(crate) fn op_worker_post_to_parent(
    state: &mut OpState,
    #[serde] value: JsValue,
) -> Result<(), std::io::Error> {
    let workers = state.borrow::<Workers>();
    let port = workers.port.as_ref().ok_or_else(not_a_worker)?;
    port.outbound
        .send(message_from_value(value))
        .map_err(|_| worker_error("rt:workers: parent is gone"))
}

/// `op_worker_port_cell` — the runtime cell carrying `parentPort` arrivals.
#[op2(fast)]
pub(crate) fn op_worker_port_cell(state: &mut OpState) -> Result<u32, io::Error> {
    let existing = {
        let workers = state.borrow::<Workers>();
        if workers.port.is_none() {
            return Err(not_a_worker());
        }
        workers.port_cell
    };
    if let Some(cell) = existing {
        return Ok(cell);
    }
    let cell = rt_core::alloc_cell(state, Value::Array(Vec::new()));
    state.borrow_mut::<Workers>().port_cell = Some(cell);
    Ok(cell)
}

/// Take this tick's `parentPort` arrivals and the cell they belong to.
pub(crate) fn take_port_messages(state: &mut OpState) -> Option<(CellId, Vec<Message>)> {
    let workers = state.borrow::<Workers>();
    let cell = workers.port_cell?;
    let mut messages = Vec::new();
    if let Some(port) = workers.port.as_ref() {
        while let Ok(message) = port.inbound.try_recv() {
            messages.push(message);
        }
    }
    (!messages.is_empty()).then_some((cell, messages))
}

/// `op_worker_is_worker` — whether this runtime is a worker (it has a
/// `parentPort`). Lets `rt:net` distinguish a cluster worker replica from the
/// main runtime.
#[op2(fast)]
pub(crate) fn op_worker_is_worker(state: &mut OpState) -> bool {
    state.borrow::<Workers>().port.is_some()
}
