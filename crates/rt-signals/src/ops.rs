//! Frozen op names owned by this crate (see `contracts.md` §2).

/// Drain the update buffer and apply it inside one `batch()`.
pub const OP_DRAIN: &str = "op_sig_drain";
/// Cheap read of a native cell's current value.
pub const OP_CELL_READ: &str = "op_sig_cell_read";
/// Register interest in a source; produces a cell.
pub const OP_WATCH: &str = "op_sig_watch";
/// Drop interest (scope disposal).
pub const OP_UNWATCH: &str = "op_sig_unwatch";
/// Snapshot of runtime metrics as cells.
pub const OP_METRICS: &str = "op_sig_metrics";

/// Every op this crate owns, in freeze order.
pub const ALL: &[&str] = &[OP_DRAIN, OP_CELL_READ, OP_WATCH, OP_UNWATCH, OP_METRICS];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_names_are_namespaced_and_unique() {
        for op in ALL {
            assert!(op.starts_with("op_sig_"), "bad prefix: {op}");
        }
        let mut seen = ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ALL.len(), "duplicate op name");

        assert_eq!(OP_DRAIN, "op_sig_drain");
        for op in ALL {
            assert!(
                !op.contains("poll"),
                "our identifiers say drain, not poll: {op}"
            );
        }
    }
}
