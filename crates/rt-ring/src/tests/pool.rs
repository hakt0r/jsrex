use super::support::run;
use crate::{BufRef, Reactor};

const SLOT: usize = 4096;
const COUNT: usize = 4;

/// Returning an arena to the pool and taking it again must not register a new
/// arena or issue a registration syscall: this is the churn a per-request
/// register/drop cycle used to pay.
#[test]
fn returned_arenas_are_reused_without_registering_again() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        r.register_arena(4096, 4).expect("recv arena");

        let first = r.acquire_arena(SLOT, COUNT).expect("first arena");
        assert!(r.return_arena(first), "an idle arena is pooled");

        let syscalls = r.registration_syscalls();
        let count = r.arena_count();
        for _ in 0..100 {
            let id = r.acquire_arena(SLOT, COUNT).expect("reuse");
            assert_eq!(id, first, "the pooled arena is handed back");
            assert!(r.return_arena(id));
        }
        assert_eq!(r.arena_count(), count, "steady state must not grow arenas");
        assert_eq!(
            r.registration_syscalls(),
            syscalls,
            "no registration syscalls"
        );
    });
}

/// A return requested while a view is still live is deferred until the view is
/// released, exactly like a drop — the pooled arena is not handed out early.
#[test]
fn a_returned_arena_waits_for_a_live_view() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        r.register_arena(4096, 4).expect("recv arena");
        let id = r.acquire_arena(SLOT, COUNT).expect("arena");
        let view = BufRef {
            arena: id,
            offset: 0,
            len: 16,
        };
        r.acquire(view);
        assert!(r.return_arena(id), "the return is scheduled");

        let other = r.acquire_arena(SLOT, COUNT).expect("no reuse while busy");
        assert_ne!(other, id, "a live view keeps the arena out of the pool");

        r.release(view);
        r.reclaim();
        let reused = r.acquire_arena(SLOT, COUNT).expect("reuse");
        assert_eq!(reused, id, "pooled once the view is released");
    });
}

/// The internal recv/statx arenas must never be pooled away.
#[test]
fn internal_arenas_are_never_pooled() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        let recv = r.register_arena(4096, 4).expect("recv arena");
        assert!(!r.return_arena(0), "the statx arena is internal");
        assert!(!r.return_arena(recv), "the recv arena is internal");
    });
}
