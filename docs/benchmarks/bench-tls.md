# TLS/h1 comparison — method and supporting numbers

The headline chart and the four-cell table live in the [README](../../README.md).
This file keeps the rest: CPU, tail latency, the normalised wins chart, the
exact geometry, the harness and the places where jsrex loses.

## Geometry

TLS h1, keep-alive, ECDSA P-256, `reusePort`, **no CPU pinning**:

- 16 server processes on a 32-thread box.
- Two client processes × eight threads, our own `rt-bench` client.
- Identical certificate, body and headers on every lane.
- Best of three runs; every cell below had **zero errors**.
- CPU is the server's user + system time inside the measured window, per
  completed request.

Per-cell connection counts live in the harness (64 for 12-byte, 32 for bulk,
16 for 1 MiB uploads) because one geometry cannot saturate every cell.

## CPU per request

![Server CPU per request: jsrex is lowest on 1 MiB GET and 12-byte requests; Bun is lower on uploads; Deno uses two to three times the CPU](./bench-tls-cpu.svg)

## Tail latency (p99)

![p99 latency: jsrex has the best tail on 64 KiB uploads, 1 MiB static files and 1 MiB uploads; Bun's tail is worst on 12-byte requests and Deno's on bulk](./bench-tls-p99.svg)

## Normalised wins

![Headroom against the faster of Bun and Deno: parity on 12-byte throughput, an 8% throughput gap on 1 MiB GET with a better tail, a 6% win on 64 KiB uploads, and parity on 1 MiB uploads](./bench-tls-wins.svg)

Throughput alone is not the scoreboard. The wins chart normalises CPU and p99
so that up is always better, and compares each metric against whichever peer is
stronger **on that metric**.

## The honest reading, expanded

- **12-byte GET:** parity with Bun on throughput, effectively a three-way tie
  with Deno. Deno's p99 is marginally better; jsrex's is within noise.
- **1 MiB GET:** Bun wins throughput (21,754 vs 20,069 rps, 0.92×) and CPU, but
  jsrex's p99 is 10.0 ms against Bun's 11.6 ms. Deno is roughly half the
  throughput and twice the tail.
- **64 KiB POST:** jsrex wins throughput (315,720 vs 296,829 rps) and p99
  (626 µs vs 1,312 µs). Bun still spends less CPU per request.
- **1 MiB POST:** Bun wins throughput (12,443 vs 11,976 rps) and CPU; jsrex has
  the better tail (10.8 ms vs 11.9 ms). Deno is about half the throughput with
  roughly twice the CPU and tail.

Against Deno the bulk cells are **2.0–2.2×**, and jsrex uses **2.1–2.8× less
CPU per request**. Bun still spends less CPU per upload, while jsrex has the
better p99 on three of the four cells. Making the numbers look better by pinning
a core or running one connection per process is not a game we play.

Static-GET throughput is the most provisional cell: at this geometry the client
can saturate before the servers, so prove the load generator has headroom before
optimising the server. All timings are window-based; a whole-lifetime CPU delta
would bill warm-up to the measured requests and inflate `cpu_us` by ~1.5×.

## Harness

The harness writes `scripts/bench/tls-results.json`; the charts are generated
from it, so a chart cannot drift away from the run that produced it:

```sh
cargo build --release -p rt-cli -p rt-bench
pkill -9 -x jsrex; pkill -9 -x bun; pkill -9 -x deno; pkill -9 -x rt-bench
ONLY=jsrex-adaptive,bun,deno,node SERVERS=16 CLIENTS=2 LG_THREADS=8 REPS=3 \
  WORKLOAD="12B,1MiB GET,64KiB POST,1MiB POST" node scripts/bench/_tls_multi.mjs
node scripts/bench/tls-graph.mjs
```

## Run hygiene

- `pkill -9 -x jsrex; pkill -9 -x bun; pkill -9 -x deno; pkill -9 -x rt-bench`
  first; a stray process from an aborted run eats a core.
- `engine_smoke` needs `--test-threads=4` on this host: 154 concurrent runtimes
  exceed the commit limit and produce ~18 false failures.
- Unrelated desktop load moves results 5–8 %. Compare lanes from the same
  invocation; a single-lane rerun is not an A/B.
- `/tmp` gets cleaned: regenerate the ECDSA cert and the probe files.
- A handler must stay O(1). A per-byte checksum loop once produced a bogus
  “Bun 50× faster”. `MODE=echo` reports `x-len`/`x-tail` as the integrity check.
- `perf record -p <pid>` works on your own process; `sudo` needs a password and
  `strace -p` is not permitted. Profile one saturated server, not a single-process
  run.

The method, rejected experiments and open gaps are in
[ADR-0016](../internals/decisions.md#adr-0016-ktls-is-installed-adaptively-whole-request-bodies-cross-as-arena-views).
The older per-protocol matrix is in [`benchmarks.md`](./benchmarks.md); it is
being re-measured on this methodology before it is quoted again.
