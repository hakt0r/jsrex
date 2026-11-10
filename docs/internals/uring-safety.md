# io_uring completion safety

Status: **implemented** · 2026-10-26 · decisions: ADR-0010 (completion safety)
and ADR-0011 (io_uring-native runtime) in [`decisions.md`](./decisions.md)
Scope: `crates/rt-ring`, `rt-http`, `rt-io`, `rt-net`, `rt-core` engine

The plan landed: an operation owns its resources until its terminal CQE is
reaped, close is two-phase, and the runtime parks on its own ring rather than an
epoll-backed `AsyncFd`. What follows is the invariant set that outlives the
plan — treat it as a review checklist, not a diary.

## The principle

io_uring is completion-based; Rust futures are poll-based and droppable.
Dropping a future does **not** cancel the kernel op, and the kernel may still
write into the buffer afterwards.

> An operation owns its resources until its terminal CQE is reaped.
> Cancellation is a state transition (`Cancel` submitted → target CQE reaped),
> never a syscall plus an immediate free.

We adopted that discipline in `rt-ring` itself, not ringbahn (dead, no multishot
/ provided-buffer rings / fixed files).

## Invariants

1. **Single releaser.** Only the terminal CQE retires an op; only retirement
   releases its `BufRef`s, arena slot, external id, fd, or kernel-pointed
   memory.
2. **No dropped completions.** Every reaped completion is consumed with
   `take_refs` or retired (refs released). `unwatch` may not delete a completion
   that still owns refs.
3. **Refs are one-tick.** A `BufRef` not taken within one epoch is released by
   the reactor; a longer hold needs an explicit `retain`.
4. **Cancel is a state machine.** Quiescence = the target's terminal CQE was
   reaped. `-ENOENT` is valid only when the op is absent from the slab.
5. **No release before quiescence.** No `close`, `free_slot`, `return_arena`,
   `unregister_external`, `munmap`, or handoff while any op naming the resource
   is unsettled.
6. **Lease conservation.** Every lease taken in `build_op`/`submit_*` is
   released exactly once, including every `Err` path.
7. **Close is two-phase.** `Closing` → (all owned ops settled) → `Closed`; the
   structure survives in a graveyard until then, and late CQEs settle it.
8. **Flush before park/teardown.** No path may sleep, drop, or report
   quiescence with `sq_dirty` set.
9. **Armed or terminal.** A connection's `recv_op` is always armed or being
   retired — never watched-but-dead.

## What landed

- A retire/lease primitive in `rt-ring` that is driver-agnostic; every
  submit path releases its lease on error, and `unwatch`/reap reclaim refs
  instead of dropping a completion that still owns them.
- Two-phase close in `rt-http`/`rt-net`/`rt-core`/`rt-io`: cancel first, close
  after quiescence, including handoff (`detach_connection`, `ws_handoff`).
- An io_uring-native parker (`rt-ring/src/parker.rs`); the epoll/Tokio park is
  gone from the event path.
- The file pump drains to `EAGAIN` instead of returning a slot while a send
  still names it.
- Heartbeat, stall and leak-suspect journal lines plus `op_core_ring_stats`
  counters (`inflight`, `retained`, `watched`, `arenas`, `ready_refs`, `fds`,
  `connections`); `jsrex task soak` runs the opt-in fd-stability test.

## Behavioural gate

- After 1,000 sessions/connections closed mid-op, `arena_slots_in_use` and
  `fds` return to baseline and `ready_refs == 0`.
- `CLOSE-WAIT` returns to ≤ baseline within 5 s of a 1,000-connection churn.
- The 512-health + 256-probe repro keeps health at 200 for 40 s with no
  `main loop stalled`, flat `fds` and no `CLOSE-WAIT` growth.
- `sh scripts/test.sh`, `cargo test -p rt-core --features engine` and
  `jsrex test 'js/test/**/*.smoke.js'` stay green.
