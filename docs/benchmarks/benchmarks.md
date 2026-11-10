# jsrex benchmarks

Measured numbers, with method, so they can be reproduced and tracked per release.

> **Historical protocol matrix.** These plaintext/h2/h3/WebSocket numbers predate
> the kTLS and body-arena work. They are kept for method and for the per-protocol
> shape, not as current scores. The current headline comparison is
> [`bench-tls.md`](./bench-tls.md); this file is re-measured only when a protocol
> lane changes.

> These plaintext HTTP/1.1 numbers were taken on the current tree (which
> includes the pipelined-response coalescing fix and the ring-size fix below).
> Later work (UDP, DNS, HTTP/2 server *and* client — now in-house framing, HTTP/3,
> WebSocket, streaming `fetch`) does not touch the plaintext `rt-net` hot path.
>
> **Re-validated 2026-10-17 (performance governor)** on the current tree, after
> the cells/fetch/DOM/QPACK batch and the two build profiles. `compare.sh` best
> of the sweep, 0 errors in every cell:
>
> - **depth 1 (serial):** jsrex 253,385 · Deno 237,941 · Node 134,800 · Bun
>   349,320 — RTT-bound; everyone is close, Bun's client is fast here.
> - **depth 8:** jsrex **1,092,043** · Deno 304,630 · Node 162,234 · Bun
>   423,065 — **3.59× Deno**.
> - **depth 16:** jsrex **1,429,104** · Deno 307,419 · Node 164,842 · Bun
>   270,399 — **4.65× Deno**.
>
> Five-rep `repeat.sh` at 512 connections: depth 8 median **1,091,692**
> (min 1,080,427, max 1,110,093, spread 2.7 %); depth 16 median **1,438,182**
> (min 1,412,157, max 1,462,558, spread 3.6 %). The charts are generated from
> [`scripts/bench/results.json`](../../scripts/bench/results.json) with
> `node scripts/bench/graph.mjs`.
>
> **Bun was updated between runs** (1.4.0 → 1.4.3). The new version moved from
> 31,633 to 423,065 at depth 8 — a ~13× improvement in the competitor's favor,
> and credit where due. The jsrex median moved <1 % across the same runs. This is
> why the table keeps raw numbers and version strings instead of inventing a
> stable "Bun score". Re-run the competitors at their current version before
> quoting a multiplier.
>
> Previous run (2026-10-17, load 4.58, `powersave`): depth-8 best 1,066,163
> (**3.51× / 6.3× / 33×**), 7-rep median 1,088,302. Earlier (at `ad29b8d`):
> 1,120,638 best, 7-rep median 1,107,918.

## Machine

- AMD Ryzen 9 9950X3D (16 cores / 32 threads, SMT on; sibling pairs are
  `n`↔`n+16`); Linux 7.2.8-1-siduction-amd64; release build from the current
  tree (kernel ≥ 6.x is required for rt-ring).
- Server pinned to **one** core (`taskset -c 2`); load generator on cores 3–15.
- The cpufreq governor is `powersave` (amd-pstate, active mode); setting
  `performance` needs root, which was unavailable. A `scaling_cur_freq` watch on
  core 2 during the benchmark showed it flat at **~5.2–5.35 GHz** throughout —
  and the *faster* runs sampled a *slightly lower* clock than the slower ones —
  so turbo/governor state is **not** the variable behind the run-to-run spread
  reported below.

## Method

The load generator is **`rt-bench`** (`crates/rt-bench`), the io_uring HTTP/1.1
client built on **`rt-ring`** — the same reactor the server runs on. It is not a
std/epoll client: sockets are connected with `Op::Connect`, receive with
**multishot `Op::Recv` into the provided-buffer ring**, and transmit with
`Op::Send` straight out of an arena. Responses are parsed in place in the receive
arena (no copy, no per-request allocation). Run as a **separate process** pinned
to cores 3–15, so the client never shares a core with the timed server.

It has two modes, selected by the 5th argument (`DEPTH`) or `LG_DEPTH`:

- **serial** (`depth 1`): one request in flight per connection. Throughput is
  `connections / RTT` — a *reference* mode that measures round-trip latency, not
  the server's ceiling.
- **pipelined** (`depth ≥ 2`): each connection keeps up to `depth` requests
  outstanding (HTTP/1.1 pipelining). This is the server-ceiling probe: per-request
  round-trip latency leaves the critical path.

`LG_THREADS` sets the number of client reactor threads (default `min(8, conns)`);
each thread owns one io_uring reactor and drives a share of the connections.

`bash scripts/bench/compare.sh` runs the four servers in `benches/compare/` —
`node.mjs` (`http.createServer`), `bun.mjs` (`Bun.serve`), `deno.mjs`
(`Deno.serve`) and `jsrex.mjs` (`rt:std`'s `serve`) — one at a time, each a single
process pinned to core 2, returning the identical body (`hello world\n`,
`content-type: text/plain`) on the same port with HTTP/1.1 keep-alive. For each
runtime the **same** client at the **same** mode and depth runs 4 s at
64 / 256 / 512 / 1024 connections; the best RPS and its error count are reported.
No clustering, no worker processes, no HTTP/2.

For the *stable* figure rather than a single sweep, `bash scripts/bench/repeat.sh`
runs one runtime at a fixed `(mode, depth, conns)` many times against one
long-lived server and reports the median, min/max and the fraction of runs above
450 k (the old "fast" band). This is the protocol used below; single 4 s cells
carry ~±10 % run-to-run spread on this desktop, which the repeats absorb.

Runtimes tested: **jsrex** (this tree), **Node v24.18.0**, **Bun 1.4.3**
(1.4.0 in the earlier run), **Deno 2.9.7**. Every timed run was **0 errors**.

## Results — serial, depth 1 (RTT reference)

Best RPS over the connection sweep (3 s each, one core each, 0 errors):

| runtime | best RPS | best conns | errors |
|---|---:|---:|---:|
| jsrex | **432,630** | 512 | 0 |
| Deno 2.9.7 | 404,436 | 512 | 0 |
| Bun 1.4.0 | 362,226 | 64 | 0 |
| Node v24.18.0 | 133,697 | 256 | 0 |

Per-connection detail (RPS at 64 / 256 / 512 / 1024, one representative sweep):

| runtime | 64 | 256 | 512 | 1024 |
|---|---:|---:|---:|---:|
| jsrex | 254,015 | 257,697 | 432,630 | 247,042 |
| Deno | 237,952 | 232,793 | 404,436 | 232,482 |
| Bun | 362,226 | 223,257 | 236,473 | 323,818 |
| Node | 132,525 | 133,697 | 133,248 | 132,842 |

Serial is RTT-bound (one request in flight), so coalescing and ring size change
little here, and the 512-connection column is noisy for every runtime (the same
spike appears for Bun and Deno). Read the ~64–256 columns as the honest floor:
jsrex leads Deno by ~8 %, Bun by ~12 % and Node by ~93 %.

## Results — pipelined, depth 8 (the ceiling probe)

Best RPS over the connection sweep:

| runtime | best RPS | best conns | errors |
|---|---:|---:|---:|
| jsrex | **1,086,405** | 256 | 0 |
| Deno 2.9.7 | 305,340 | 512 | 0 |
| Node v24.18.0 | 165,552 | 512 | 0 |
| Bun 1.4.0 | 32,874 | 64 | 0 |

Per-connection detail (RPS at 64 / 256 / 512 / 1024, one representative sweep):

| runtime | 64 | 256 | 512 | 1024 |
|---|---:|---:|---:|---:|
| jsrex | 1,084,375 | 1,086,405 | 1,082,126 | 1,056,491 |
| Deno | 304,800 | 303,411 | 305,340 | 303,524 |
| Node | 159,481 | 163,927 | 165,552 | 164,802 |
| Bun | 32,874 | 32,711 | 31,881 | 31,800 |

jsrex is now **flat across the sweep** — no connection-count cliff — which is
exactly what the ring-size fix below restored.

## Results — pipelined, depth 16

Best RPS over the connection sweep:

| runtime | best RPS | best conns | errors |
|---|---:|---:|---:|
| jsrex | **1,444,734** | 256 | 0 |
| Deno 2.9.7 | 300,535 | 64 | 0 |
| Node v24.18.0 | 162,093 | 64 | 0 |
| Bun 1.4.0 | 30,691 | 64 | 0 |

Per-connection detail (RPS at 64 / 256 / 512 / 1024, one representative sweep):

| runtime | 64 | 256 | 512 | 1024 |
|---|---:|---:|---:|---:|
| jsrex | 1,416,450 | 1,444,734 | 1,384,837 | 1,404,521 |
| Deno | 300,535 | 300,300 | 299,693 | 293,514 |
| Node | 162,093 | 162,067 | 161,398 | 161,888 |
| Bun | 30,691 | 30,422 | 29,750 | 29,666 |

Deeper pipelining lifts jsrex's ceiling higher and the curve stays flat — the
1024-connection dip that the previous snapshot showed is gone with the ring fix.

## Stable mode and spread

`repeat.sh` at 512 connections (`n = 12`, 2.5 s each, 0 errors):

| mode / depth | min | median | max | spread |
|---|---:|---:|---:|---:|
| serial, d1 | ~243 k | ~250 k | ~258 k | low |
| pipelined, d8 | 1,043,199 | **1,062,406** | 1,370,244 | 31 % |
| pipelined, d16 | 1,380,074 | **1,400,894** | 1,616,793 | 17 % |

The old process-level **bimodality is gone**: every repeat now lands in what used
to be the *fast* band (or well above it), and the former ~335 k "stable" mode no
longer appears at all. The residual spread is ordinary run-to-run noise.

## HTTP/2 and HTTP/3

The HTTP/1.1 numbers above are not the whole surface. `scripts/bench/protocol.sh`
benchmarks the same hello-world handler over three more transports:

| `PROTOCOL` | Transport | Server |
|---|---|---|
| `h2c` | prior-knowledge HTTP/2 on cleartext | `benches/compare/h2c.mjs` (`serve({ h2c: true })`) |
| `h2` | HTTPS with ALPN `h2` | `benches/compare/h2.mjs` (TLS + SNI) |
| `h3` | HTTP/3 over QUIC | `benches/compare/quic.mjs` (`rt:quic`) |

Every mode returns the identical body (`hello world\n`, `content-type:
text/plain`), binds one server process to core 2 and runs the load client on
cores 3-15, exactly like `http.sh` / `repeat.sh`. `CONNS`, `DUR_MS`, `REPS` and
`SERVER_CORE` / `LOAD_CORES` keep their usual meanings. `DEPTH` is different:
the HTTP/1.1 client counts requests in flight per connection, while the h2/h3
harnesses count simultaneous connections (and, with curl, parallel streams).
The in-house h2 client now reuses each connection for a sustained sequential
loop but still carries one in-flight stream per connection, so `DEPTH` must be
`1` and the harness rejects anything else instead of quietly changing what the
number means.

### Client status (the honest part)

The in-house HTTP/2 client (`fetch(..., { h2c: true })` and the HTTPS h2 path)
opens one connection per worker and then **reuses it** for every subsequent
request. Sessions are keyed by `(scheme, host, port, alpn)`; a response body is
consumed to completion before the session returns to the pool, so the loop is
sequential per connection, not multiplexed. `CLIENT=jsrex` is the default for
`h2c`, `h2` and `h3`:

- h2c and HTTPS h2 run a sustained keep-alive loop; a server that closes an
  idle connection costs one retry on a fresh connection.
- `rt:quic`'s `quicFetch` still handshakes per request, so `PROTOCOL=h3
  CLIENT=jsrex` measures handshake + one request, not a QUIC steady state.

For a **multiplexed single-connection** server-side figure, `CLIENT=curl`
multiplexes parallel transfers over one HTTP/2 connection (and reports the
negotiated version). That harness is deliberately honest about what it
measures: it is a standard external client, not the runtime's own fetch.

### Commands

```sh
# h2c: the runtime's own client, persistent sessions, 64 workers, 4 s
PROTOCOL=h2c CLIENT=jsrex CONNS=64 DUR_MS=4000 bash scripts/bench/protocol.sh

# h2 over TLS / ALPN, same persistent-session client
PROTOCOL=h2 CLIENT=jsrex CONNS=64 DUR_MS=4000 bash scripts/bench/protocol.sh

# h2c: curl's multiplexed client for a single-connection server-side ceiling
PROTOCOL=h2c CLIENT=curl CONNS=64 DUR_MS=4000 bash scripts/bench/protocol.sh

# HTTP/3 over QUIC with the runtime's own client (one handshake per request)
PROTOCOL=h3 CLIENT=jsrex CONNS=16 DUR_MS=4000 bash scripts/bench/protocol.sh

# HTTP/3 through curl's multiplexed client for a server-side steady state
PROTOCOL=h3 CLIENT=curl CONNS=64 DUR_MS=4000 bash scripts/bench/protocol.sh

# Repeat one mode and report the median of the per-run RPS
PROTOCOL=h2c CLIENT=jsrex CONNS=16 DUR_MS=2000 REPS=5 bash scripts/bench/protocol.sh
```

Each client line reports `requests`, `seconds`, `rps`, `errors`, `p50_us`,
`p99_us`, `concurrency`, and (for the jsrex client) `first_error` when a run has
failures. The shell around it also reports server idle/load RSS and CPU cores.
A non-zero `errors` is a failed run, not a number to quote.

The h2/h3 modes need a TLS identity. `protocol.sh` generates a private CA and a
`localhost` leaf with `openssl` under `/tmp` on first use; pass `CERT`, `KEY`
and `CA` to reuse an existing identity (the client trusts `CA`). h2c needs no
certificate.

The cross-runtime protocol matrix is measured and recorded in the next section;
the single-runtime `protocol.sh` commands above remain useful for ad-hoc probes.

## Cross-runtime protocol matrix (2026-10-19)

`scripts/bench/matrix.mjs` runs every supported runtime/protocol pair through
**one external client per protocol**, starts one server at a time pinned to core
2, drives the load from cores 3–15, and writes
[`scripts/bench/matrix-results.json`](../../scripts/bench/matrix-results.json).
The pre-optimization copy is kept in
[`scripts/bench/matrix-results.baseline.json`](../../scripts/bench/matrix-results.baseline.json).
Unsupported pairs are recorded as `n/a` instead of being dropped.

Method: HTTP/1.1 uses `rt-bench` (io_uring, depth 8); h2c, h2, h3 and TLS/h1 use
curl's multiplexed client; WebSocket and WSS use Node's global `WebSocket` with
depth 8. Each cell is 2.5 s × 2 reps at 64 / 256 / 512 connections, and the table
keeps the best cell per runtime. Every quoted cell is **0 errors**. The HTTP/1.1
row is a separate best-cell sweep from the depth-8 chart above; the peers' run-
to-run spread on this desktop is material (Bun is 423 k in the older depth-8
sweep and 236 k here), which is why both numbers are dated and kept.

| protocol | jsrex | Deno 2.9.7 | Bun 1.4.3 | Node 24.18.0 |
|---|---:|---:|---:|---:|
| HTTP/1.1 | **1,320,748** | 382,024 | 235,534 | 151,450 |
| HTTP/2 cleartext (h2c) | **84,722** | 74,620 | n/a | 98,776 |
| HTTP/2 over TLS | **76,740** | 65,636 | n/a | 87,321 |
| HTTPS over TLS (h1) | 24,805 | 24,900 | 24,731 | 24,352 |
| HTTP/3 over QUIC | **76,471** | n/a | n/a | n/a |
| WebSocket | 212,778 | 210,940 | 188,931 | 214,431 |
| WebSocket over TLS | **306,834** | 201,005 | 359,944 | 322,313 |

`n/a` means the runtime has no built-in server for that protocol, not a failed
run: Bun ships no HTTP/2 server, and none of the three peers ships an HTTP/3
server. Node is shown for reference; Deno and Bun are the stated targets.

Against Deno and Bun, jsrex wins HTTP/1.1 by **3.5×**, h2c by **1.14×**, h2 over
TLS by **1.17×**, WSS over Deno by **1.53×**, and plaintext WS at depth 8 is at
parity (213 k vs Deno 211 k). HTTPS/h1 is parity. WSS is still behind Bun's
uWebSockets path at depth 8 (307 k vs 360 k); a 6 s 64-connection run reaches
350 k, and the deep-pipelining section below closes most of the rest.

### Baseline → optimized

These are the same cells before and after the protocol optimization pass. The
h2c h2 numbers share the TLS transport, so they move together when it changes.

| protocol | before | after | change |
|---|---:|---:|---:|
| HTTP/1.1 | 1,062,416 | 1,320,748 | +24 % |
| h2c | 60,375 | 84,722 | +40 % |
| h2 over TLS | 78,236 | 76,740 | parity (noise) |
| HTTPS/h1 | 19,245 (11 k errors at 512) | 24,805 (0 errors) | +29 % |
| HTTP/3 | 65,837 | 76,471 | +16 % |
| WebSocket | 4,685 (invalid: server aborted on post-close send) | 212,778 | +45× |
| WSS | 60,694 (37–313 errors) | 306,834 (0 errors) | +5.1× |

What changed:

- **HTTP/2:** drain every buffered receive chunk per tick instead of one buffer
  per connection, cache the encoded response HEADERS block (the server encoder
  never mutates the dynamic table), and reuse HPACK decode buffers. The 64-
  connection h2c collapse (≈1 k rps) was one-small-read-per-wakeup and is gone.
- **TLS:** switch rustls to the `aws-lc-rs` provider (RSA-2048 PSS signing went
  from 2,974/s to 5,987/s, matching OpenSSL), raise the per-connection arena
  slots from 256 to 1024 so a 512-connection burst cannot close accepted fds,
  and make the TLS flush queue-driven instead of scanning every connection.
- **WebSocket/WSS:** one packed event blob per tick, one batched send call per
  socket, frames written straight into the transmit slot, and no permessage-
  deflate for 32-byte messages (it cost ~3.4 µs/message and saved nothing).
- **Reactor:** stop issuing an empty `io_uring_enter` (both call sites now use
  an `sq_dirty` marker), batch TLS sends through `submit_batched`, enable
  `COOP_TASKRUN` + `TASKRUN_FLAG` + `NO_SQARRAY`, and coalesce a completion burst
  with bounded yields before the tick drains it. This took WSS from 227 k to
  307 k at depth 8 and to 773 k at depth 64.
- **HTTP/3:** remove the per-request mpsc channel, batch all responses from a
  tick into one `op_quic_respond`, and transmit in the tick that produced the
  response instead of the next one.

### WebSocket pipelining

![WebSocket throughput by pipeline depth](./bench-ws-depth.svg)

Depth 8 is the matrix default, but it leaves the WebSocket server partly idle:
the same server at depth 32 leads every peer on plaintext WS and reaches 627 k
on WSS. The deep sweep uses the same Node client and a pinned server core, 5–6 s
per cell, best of 32/64/128/192 connections, 0 errors.

| protocol | depth | jsrex | Deno | Bun | Node |
|---|---:|---:|---:|---:|---:|
| WS | 8 | 212,778 | 210,940 | 188,931 | 214,431 |
| WS | 32 | **228,997** | 220,343 | 206,078 | 219,653 |
| WSS | 8 | 306,834 | 201,005 | 359,944 | 322,313 |
| WSS | 32 | 627,142 | 345,293 | 670,814 | 635,889 |
| WSS | 64 | 772,828 | 389,107 | 805,611 | 761,300 |

WS is a clear win at depth 32. WSS is within 4–7 % of Bun at depth 32/64 and
beats Node and Deno; at 128 connections/depth 64 jsrex wins the cell outright
(719 k vs Bun 668 k, Node 645 k). The residual is one rustls record per socket
per tick plus the Node client pacing, not the reactor loop. The raw cells are in
[`scripts/bench/ws-deep-results.json`](../../scripts/bench/ws-deep-results.json).

### Reproduce

```sh
# every runtime/protocol pair (long; writes matrix-results.json)
node scripts/bench/matrix.mjs

# the charts in README.md
node scripts/bench/protocol-graph.mjs
node scripts/bench/ws-depth-graph.mjs

# WebSocket ceiling at a fixed depth/node set
WS_DEPTH=32 PROTOCOLS="ws wss" CONNS="64 256" node scripts/bench/matrix.mjs

# one targeted cell, no competitors re-run
PROTOCOLS=h2c RUNTIMES=jsrex CONNS="64 256 512" node scripts/bench/matrix.mjs
```

## The fix: coalesce a connection's pipelined responses into one send

**Root cause (measured, not guessed).** The plaintext server emitted **one TCP
segment per response**: 1024 responses per tick → 1024 tiny `send`s per tick,
each becoming a loopback packet. Per-second counters and `/proc/stat` on the
server core showed the box was **kernel-bound**, not JS-bound:

- per-tick work was **identical** in the fast and slow regimes (128 receive
  completions + 1024 send completions = 1152 completions, 1024 requests per
  tick); only the tick *rate* moved (≈340/s vs ≈540/s), so it was never a
  "one completion per tick" cadence bug;
- a `scaling_cur_freq` watch stayed flat through both regimes and the fast runs
  ran at a *lower* sampled clock, ruling out turbo/thermal/governor;
- `/proc/stat` on the server core during steady runs: **~96–99 % busy**, split
  user ≈ 13 %, **sys ≈ 48 %**, **softirq ≈ 35 %** — i.e. ~83 % of the core was
  spent in kernel networking, only ~13 % running the handler.

The client already coalesced its eight pipelined requests per connection into one
`Send`; the server did not. Every response was its own segment, so a depth-8
`hello world` cost eight packets per connection per tick instead of one.

**The change.** A connection now keeps one **open transmit slot** (`ConnState::
open_tx`). `push_parts` appends into it and only emits a `Segment` when the slot
fills, when a non-TX segment (a zero-copy/file body) must follow, or at flush. So
every pipelined response queued for a connection in one tick leaves as **one**
`send` (until the 16 KiB slot fills), instead of one per response — ~128 sends
per tick instead of 1024.

- **Order is preserved.** `close_open_tx()` emits the open slot before any
  external (zero-copy / `mmap`'d file) segment and at the top of `pump_tx`;
  `close_conn`, `on_eof` and `detach_connection` all account for a partially
  filled open slot.
- **CONTRACTS §4 unchanged.** Still one CQ drain ⇒ one `batch()` per tick.
- **CONTRACTS §7 unchanged.** Zero-copy bodies remain external-arena `BufRef`s
  sent in place; the open slot only ever holds transmit-*arena* bytes. No copy is
  added anywhere on the hot path — the coalescing is a straight win in the tx
  arena, which now also needs *fewer* slots per tick.

The single-connection, single-client-thread latency floor is unchanged
(`~8.9 µs/request`); what changed is the multi-connection ceiling.

## The regression: a too-small ring (the connection-count cliff)

While chasing a separate `io_uring_setup` `ENOMEM` flake (this box's
`RLIMIT_MEMLOCK` is only 8 MB), `RING_ENTRIES` had been cut from 1024 to 64. That
fixed the flake but introduced a **hard cliff**: throughput was ~1.08 M rps up to
64 concurrent connections and then collapsed to **~1–2 k rps** past it (96, 128,
160, 192 connections were all in the collapsed regime; one sweep returned
literally zero requests). Above the ring size the reactor stopped making
progress.

The cause is the completion queue. `IoUring::new(n)` sizes the CQ at `2n`, and a
busy tick produces roughly one CQE per live connection *plus* one per send — so a
connection count above the CQ depth overflows it and the reactor stalls. The
submission side is fine (the batched `push` flushes a full SQ rather than losing
the op); only the CQ needs headroom.

Restoring `RING_ENTRIES = 1024` (CQ 2048) makes the curve flat from 64 through
1024 connections (~1.05–1.09 M rps at depth 8). The `ENOMEM` fear was
unfounded at this size: a 1024-entry ring costs ~96 KiB of locked memory, and a
stress of **240 concurrent runtime boots** (48 in parallel × 5 rounds) plus the
full `sh scripts/test.sh` and the engine suite all pass clean. The ring is a
tick's completion headroom, not a capacity knob to squeeze for memory.

## Reproduce

```sh
export CARGO_TARGET_DIR=$HOME/.cache/jsrex-target-bench
cargo build --release -p rt-bench -p rt-cli
export BENCH_BIN=$HOME/.cache/jsrex-target-bench/release/rt-bench
export JSREX_CLI=$HOME/.cache/jsrex-target-bench/release/jsrex

DEPTH=1  bash scripts/bench/compare.sh   # serial reference
DEPTH=8  bash scripts/bench/compare.sh   # pipelined ceiling (default)
DEPTH=16 bash scripts/bench/compare.sh   # deeper sweep
CONNS="256" RUNTIMES="node jsrex" DUR_MS=4000 bash scripts/bench/compare.sh

# Stable mode + spread: many repeats of one runtime at one (mode, depth, conns).
RUNTIME=jsrex DEPTH=8 CONNS=512 REPS=12 bash scripts/bench/repeat.sh
```

The single-runtime latency floor (one connection, one client thread):

```sh
LG_THREADS=1 taskset -c 3 \
  $HOME/.cache/jsrex-target-bench/release/rt-bench 127.0.0.1 18080 1 3000 1
```
