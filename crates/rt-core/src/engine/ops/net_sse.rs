use std::io;

use deno_core::op2;
use deno_core::OpState;

use super::super::super::RuntimeState;

/// `op_net_sse_new` — allocate the `String` cell that drives an SSE stream.
///
/// `rt:net`'s `sse(source)` calls this once per source (when the source is not
/// already backed by a native cell) and mirrors the signal's value into the cell
/// via [`op_net_sse`]. The server reads the cell once per tick and emits a frame
/// when it moves (`contracts.md` §4), so one drain still yields one batch.
#[op2(fast)]
pub(crate) fn op_net_sse_new(state: &mut OpState) -> u32 {
    state
        .borrow_mut::<RuntimeState>()
        .signals
        .alloc(String::new())
}

/// `op_net_sse` — push an SSE source's current value into its `String` cell.
#[op2(fast)]
pub(crate) fn op_net_sse(
    state: &mut OpState,
    cell: u32,
    #[string] value: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    if rt.signals.get::<String>(cell).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt:net: cell {cell} is not an SSE source"),
        ));
    }
    rt.signals.set::<String>(cell, value);
    Ok(())
}
