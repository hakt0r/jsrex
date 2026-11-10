# Benchmarks

Measurements, the method behind them, and the parts we lose. The numbers are
best-of-three on a single machine; treat them as a shape, not a guarantee.

Back to the [documentation index](../README.md) · [API reference](../api/README.md)

| Page | What it covers |
| --- | --- |
| [Benchmarks](./benchmarks.md) | The per-protocol matrix: h1, h2, h3, WebSocket |
| [TLS/h1 benchmark](./bench-tls.md) | CPU, p99, method, harness and caveats |
| [Message bus](./bus.md) | Fan-out cost at one copy per publish |
| [Binary size](./size.md) | What the release binary costs, by crate and feature |

## Charts

- [HTTPS/h1 throughput](./bench-tls-rps.svg)
- [HTTPS/h1 CPU per request](./bench-tls-cpu.svg)
- [HTTPS/h1 p99 latency](./bench-tls-p99.svg)
- [HTTPS/h1 normalised wins](./bench-tls-wins.svg)
- [Per-protocol throughput](./bench-protocols.svg)
- [Per-protocol wins](./bench-wins.svg)
- [Scale](./bench-scale.svg)
- [Bulk throughput](./bench-throughput.svg)
- [Binary size: V8 vs QuickJS, side by side](./size-compare.svg)
- [Binary size by crate, V8](./size.svg)
- [Binary size by crate, QuickJS](./size-quickjs.svg)
- [WebSocket depth](./bench-ws-depth.svg)

## Reproduce

The harness lives in [`scripts/bench/`](../../scripts/bench/): `protocol.sh` for
the per-protocol matrix, `_tls_run.mjs` for the TLS cells, and the `*-graph.mjs`
generators that write the SVGs above.
