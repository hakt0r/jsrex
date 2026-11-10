# Reactivity audit

Status: **historical** · 2026-10-17 · the resolution table is authoritative; the
original finding-by-finding evidence has been pruned. Line references reflect
the tree at audit time.

**Verdict.** The core of the thesis is real: native sources write
`(cell, version)` updates, `__jsrexTick` drains the ring once and applies the
whole batch inside one `batch()`, and the plaintext HTTP path genuinely parses
request bytes in the receive arena and aliases `BufRef`s through one cached
`ArrayBuffer` per arena. The audit found that several edges did not hold —
worker messages and webview events were never flushed, `rt:cells.watch` was a
timer sweep, and the loop silently downgraded to a 1 ms cadence whenever any
polling source existed. Those are now fixed; the remaining deviations are
listed below.

## Resolution status (post-fix)

| # | Finding | Status |
|---|---|---|
| 1 | Worker messages never delivered | **fixed** — one `RuntimeState.signals` registry; `op_worker_drain` runs before `op_sig_drain`; no manual flush |
| 2 | `rt:cells.watch` timer sweep / cv not cross-runtime | **fixed** — per-cell `tokio::sync::watch`, async `op_cell_next`, cancellable watch; no `setTimeout` |
| 3 | Loop downgraded to a timer | **fixed** — always `op_core_wait`; `op_core_poll_sources` deleted |
| 4 | 0 ms polling chains | **partial** — `adopted()` now awaits a native adopt/channel-close op; `adoptRequests` still polls, and the broadcast/MessagePort buses remain timer-driven |
| 5 | Webview events never flushed | **fixed** — `__flushUi` hook called from the tick |
| 6 | WS/UDP close leaves a pending recv parked | **fixed** — cancel tokens + `ws_slot`; both resolve close/`null` |
| 7 | fileSignal/envSignal cannot be disposed | **fixed** — `op_os_unwatch` removes `files`/`envs`; scope tracking added |
| 8 | fileSignal view lifetime | **documented** — borrowed view is one tick; `retain()` is the named copy |
| 9 | Silent delta loss for slow watchers | **fixed** — `{ gap: true, from, to }` is surfaced |
| 10 | Zero-copy overclaims | **partial** — process output and the EventSource parser deliver arena views; WebSocket frames and client h2 DATA still copy |

## Remaining deviations

- **`adoptRequests` and the broadcast/MessagePort buses poll.** The handoff case
  has no native wake path; the buses re-arm a 0 ms timer. In this runtime
  `setTimeout(0)` is a real sleep that resolves immediately, so an open channel
  keeps the loop runnable. The fix is a reactor-backed readable source or folding
  the drain into the tick with idle backoff.
- **WebSocket and client HTTP/2 copies.** A WebSocket view cannot simply alias
  the receive arena: one slot may hold several frames while a frame may span
  slots, and the payload is rewritten in place (unmask, reassemble,
  inflate-decode). Client h2/h2c bodies are `Chunk::Owned`.
- **`fileSignal` views are one-tick.** `toView` materializes borrowed views and
  `publish` releases the previous ref before storing the next; a handler that
  keeps `sig.value` across a change reads reused memory. `retain()` is the named
  copy.
- **`request.forward` copies metadata and body.** The zero-copy unit is the
  connection, not a parsed request (CONTRACTS §7, ADR-0007).
- **Inline response bodies and TLS response bodies are staged** in the tx arena
  before the kernel sees them; body functions that return a fresh
  `Uint8Array` must be copied. `new Response(file(path))` is `mmap` and sent in
  place.
- **Stitched requests (spanning receive slots) are copied once.**
- **`sharedSignal` bytes live in the bus segment.** Each subscriber reads a
  `Uint8Array` view over the shared block; a rewrite invalidates the previous
  view, the same lifetime rule as a bus frame.
- **`envSignal` cannot be kernel-woken.** Linux has no env-change notification;
  re-reading per tick is honest.
- **`rt:async` native ops are unused by the JS surface.** `op_async_scope_track`
  is a no-op placeholder and `op_async_join` always errors; the JS surface uses
  promises and a manual disposer list.
- **`rt:quic` `connectionCount()` is a function, not a signal**, unlike
  `rt:net`/`rt:http`.
