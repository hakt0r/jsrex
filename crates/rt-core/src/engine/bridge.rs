//! Signal-cell access for extensions above `rt-core`.

use deno_core::OpState;
use rt_ring::{BufRef, OpId};
use rt_signals::CellId;

use super::RuntimeState;

/// The `(op, cell)` handle returned by every submit op. A 2-tuple serializes
/// straight to a JS array `[op, cell]` with no derive (serde has built-in tuple
/// impls), which keeps `rt-core` free of a direct `serde` dependency.
pub(crate) type Submitted = (OpId, CellId);

/// A `BufRef` in serde form — the JS-visible `{ arena, offset, len }` that a
/// view is materialized from (contracts.md §7).
#[derive(Clone, Copy, Debug, deno_core::serde::Serialize, deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct BufRefArg {
    pub(crate) arena: u32,
    pub(crate) offset: u32,
    pub(crate) len: u32,
}

impl From<BufRef> for BufRefArg {
    fn from(r: BufRef) -> Self {
        Self {
            arena: r.arena,
            offset: r.offset,
            len: r.len,
        }
    }
}

impl From<BufRefArg> for BufRef {
    fn from(r: BufRefArg) -> Self {
        BufRef {
            arena: r.arena,
            offset: r.offset,
            len: r.len,
        }
    }
}

/// Allocate a cell in this runtime's signal registry for an extension above
/// `rt-core`, so its updates ride the runtime's one per-tick `op_sig_drain`
/// batch instead of a second registry (`contracts.md` §4).
pub fn alloc_cell<T: 'static + Send>(state: &mut OpState, value: T) -> CellId {
    state.borrow_mut::<RuntimeState>().signals.alloc(value)
}

/// Store a value in a runtime cell and queue its update for this tick.
pub fn set_cell<T: 'static + Send>(state: &mut OpState, cell: CellId, value: T) -> u64 {
    state.borrow_mut::<RuntimeState>().signals.set(cell, value)
}
