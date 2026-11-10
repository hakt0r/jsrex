//! The `BroadcastChannel` bus ops (both parent and worker side).
//!
//! Each runtime joins the process-wide bus once, while it has any broadcast
//! channel open, and drains its inbox on its own tick. The sender's id is carried
//! on every post so the bus never echoes a message back to its own runtime.

use std::io;
use std::sync::Arc;

use deno_core::serde_json::Value;
use deno_core::{op2, OpState};

use crate::bus::{self, Payload};

use super::bridge::{worker_error, JsValue};
use super::state::{BroadcastMember, Workers};

/// `op_worker_broadcast_join` — join the process-wide bus for this runtime.
#[op2(fast)]
pub(crate) fn op_worker_broadcast_join(state: &mut OpState) {
    let workers = state.borrow_mut::<Workers>();
    if workers.broadcast.is_some() {
        return;
    }
    let (id, inbox) = bus::join();
    workers.broadcast = Some(BroadcastMember { id, inbox });
}

/// `op_worker_broadcast_leave` — leave the bus (the last channel closed).
#[op2(fast)]
pub(crate) fn op_worker_broadcast_leave(state: &mut OpState) {
    let workers = state.borrow_mut::<Workers>();
    if let Some(member) = workers.broadcast.take() {
        bus::leave(member.id);
    }
}

/// `op_worker_broadcast_post` — publish `value` on `name` to every *other*
/// runtime on the bus.
#[op2]
#[serde]
pub(crate) fn op_worker_broadcast_post(
    state: &mut OpState,
    #[string] name: String,
    #[serde] value: JsValue,
) -> Result<(), io::Error> {
    let workers = state.borrow::<Workers>();
    let member = workers.broadcast.as_ref().ok_or_else(not_joined)?;
    let payload: Payload = Arc::new(value.0);
    bus::post(member.id, &name, payload);
    Ok(())
}

/// `op_worker_broadcast_take` — drain this runtime's pending arrivals as
/// `[name, value]` pairs.
#[op2]
#[serde]
pub(crate) fn op_worker_broadcast_take(state: &mut OpState) -> Vec<JsValue> {
    let workers = state.borrow::<Workers>();
    let Some(member) = workers.broadcast.as_ref() else {
        return Vec::new();
    };
    bus::take(&member.inbox)
        .into_iter()
        .map(|(name, payload)| entry(name, payload))
        .collect()
}

/// One drained arrival as the JS-visible `[name, value]` pair. An opaque payload
/// reads back as `null`, never a leak of the Rust type.
fn entry(name: String, payload: Payload) -> JsValue {
    let value = payload
        .downcast_ref::<Value>()
        .cloned()
        .unwrap_or(Value::Null);
    JsValue(Value::Array(vec![Value::String(name), value]))
}

fn not_joined() -> io::Error {
    worker_error("rt:workers: broadcast post before the channel joined the bus")
}
