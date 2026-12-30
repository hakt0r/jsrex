<div align="center">
  <img src="logo.png" alt="jsrex — a T-rex eating the Deno dino" width="150">
</div>

<h1 align="center">jsrex</h1>

<p align="center"><em>The Deno dino is the appetizer.</em></p>

<p align="center"><a href="https://github.com/the-shop/mitnc/blob/v1.1/LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.1-red.svg" alt="License: MITNC-1.1"></a></p>

<p align="center"><a href="https://hakt0r.github.io/jsrex/">homepage</a> · <a href="https://github.com/hakt0r/jsrex">github mirror</a> · <a href="https://github.com/hakt0r/jsrex/tree/master/docs">docs</a></p>

**Start here:** [Getting started](./docs/getting-started.md) · [API reference](./docs/api/README.md) · [Guides](./docs/README.md) · [Benchmarks](./docs/benchmarks/benchmarks.md)

**jsrex** (/dʒeɪ.ɛs.rænəˈsɔːrəs rɛks/ — *"jay-es-rannosaurus rex"*) is a reactive
JavaScript runtime for Linux backends and desktop tools. Everything that keeps
changing is a signal: files, environment, clocks, processes, sockets, the
runtime's own lifecycle. Promises are for things that happen once; signals are
for things that keep happening.

Underneath there is one `io_uring` ring per runtime thread, kernel buffers mapped
straight into V8, and one completion-queue drain per tick that lands as one
`batch()` and one effect flush. The kernel talks to JS in batches — not one event
at a time and a syscall bill on the invoice.

> **Working runtime, pre-1.0.** Not a scaffold and not a demo reel: the server,
> TLS, HTTP/2, HTTP/3, WebSocket, workers and handoff are code, not bullet
> points. Contracts are frozen in [`contracts.md`](./contracts.md); backwards
> compatibility is not, even with ourselves.

---

## Quickstart

```sh
cargo build --release -p rt-cli                      # headless
cargo build --release -p rt-cli --features desktop   # + GPU, audio, webview
```

No `package.json`, no lockfile, no `node_modules`, no bundler, no `tsconfig.json`.
The first build compiles V8 and is long; incremental builds are seconds. The
result is one self-contained binary — no `js/` directory to copy, no runtime
tarball to deploy.

```sh
jsrex repl                       # persistent session, top-level await
jsrex run ./app.js               # a path, or an `rt:` specifier
jsrex eval "import { signal } from 'rt:std'; console.log(signal(1).value)"
```

A server in 20 lines:

```js
import { serve, signal, computed } from 'rt:std'

const count = signal(0)
const views = computed(() => `views: ${count.value}\n`)

serve({ port: 3000 }, () => {
  count.value += 1
  return new Response(views.value, { headers: { 'content-type': 'text/plain' } })
})
```

`serve` binds on the ring; the tick loop drives it. Save as `server.mjs`, run
`jsrex run server.mjs`, then `curl localhost:3000`. For the everyday loop —
static fallback, local CA, restart on save — export the handler and run
`jsrex serve app.js --https --watch` ([dev server](./docs/guides/dev-server.md)).

Routing is the same shape, not a framework:

```js
import { serve, router, Response } from 'rt:std'

const routes = router()
  .get('/', () => new Response('home\n'))
  .get('/users/:id', (request, { params }) => Response.json({ id: params.id }))
  .mount('/assets', () => new Response('asset\n'))
  .host('*.example.com', () => new Response('wildcard\n'))
  .fallback(() => new Response('not found\n', { status: 404 }))

serve({ port: 3002 }, routes.handler)
```

TLS with SNI and hot reload is a `serve({ tls })` option, not a sidecar. There is
no router dependency, no middleware package, no callback pyramid to untangle at
2 a.m.

## Everyday workflow

```sh
jsrex run ./app.js                          # run a module, args forwarded
jsrex task build                            # run ./tasks/build.js, args forwarded
jsrex serve app.js --https --watch          # dev server: local CA, restart on save
jsrex test 'js/test/**/*.smoke.js'          # every suite, one process per file
jsrex compile ./app/main.mjs --out ./app    # one self-contained binary
jsrex add npm:preact@10                     # vendor a package, no node_modules
jsrex deploy                                # push using .jsrex.json
jsrex deploy engine --all --ref main --health  # roll the runtime to the fleet
jsrex cloud status                          # desired vs live
```

`task` runs a script from `./tasks` with its arguments forwarded, the
`package.json`-scripts analogue ([tasks](./docs/guides/tasks.md)). `add` fetches
the module graph, rewrites imports to relative files, vendors it under `vendor/`,
and writes one `importmap.json` entry ([packages](./docs/guides/packages.md)).
`compile` appends your entry and its reachable modules to a copy of the binary
([compile](./docs/api/compile.md)). `deploy` reads `.jsrex.json`, resolves the
node and token, and pushes a `JSRX1` bundle.
`deploy engine --all --ref … --health` is the supported rollout path for the
runtime itself: one build per architecture, install over SSH, then wait for the
probes.

## Development

The runtime loads modules as `.so`s from `$JSREX_MODULES`, else from `modules/`
next to the executable. The engine-feature `cargo test` runs and `jsrex test`
exercise the real modules, not compiled-in ops, so stage the dev module tree
next to the debug binary before either:

```sh
cargo build -p rt-cli          # once, so target/debug exists
jsrex task modules             # builds every module with JREX_BUILD_ID=dev
                               # and prints target/debug/modules
```

`jsrex task modules` calls `scripts/modules.sh debug target/debug` and honours
`JREX_BUILD_ID` (default `dev`, matching `rt-core`). Re-run it after touching a
module crate. To see and install modules:

```sh
jsrex modules                          # what this installation carries
jsrex modules --json                   # machine-readable
jsrex modules --remote --from <url>    # what a remote source offers
jsrex add rt:all --from <dir>          # install every module from <dir>
jsrex add rt:gpu rt:audio --from <dir> # or just the ones you need
jsrex add rt:gpui --from <dir>         # native GPUI windows (desktop only)
jsrex add rt:ui/webview --from <dir>   # WebKitGTK windows (desktop only)
```

`rt:all` is install-time convenience: it expands to every module in the source
manifest and is not itself a runtime grant. See
[native modules](./docs/internals/modules.md) for the ABI and the loader.

`jsrex compile` records the reachable `rt:` modules, but it does not bundle
`.so` files: a compiled binary resolves modules from `$JSREX_MODULES`, then
`modules/` next to the executable. Ship it beside the installation's `modules/`
or start it with `JSREX_MODULES` set.

## Documentation

Everything lives under [`docs/`](./docs/README.md). Start where your task is.

| I want to… | Read |
| --- | --- |
| Install and build my first app | [Getting started](./docs/getting-started.md) |
| Look up an import (`rt:std`, `rt:io`, …) | [**API reference**](./docs/api/README.md) |
| Serve HTTP, TLS, streams, WebSockets | [API: net](./docs/api/net.md) · [http](./docs/api/http.md) · [streaming](./docs/guides/streaming.md) · [TLS](./docs/guides/tls.md) |
| Use signals and reactive resources | [API: signals](./docs/api/signals.md) · [io](./docs/api/io.md) · [os](./docs/api/os.md) |
| Persist state with durable cells | [API: cells](./docs/api/cells.md) · [durable objects](./docs/data/durable-objects.md) |
| Run child processes and workers | [API: process](./docs/api/process.md) · [workers](./docs/api/workers.md) · [async](./docs/api/async.md) |
| Write tests | [Test runner](./docs/guides/test-runner.md) · [API: test:runner](./docs/api/test-runner.md) |
| Run project scripts | [Tasks](./docs/guides/tasks.md) |
| Add a package without a package manager | [Packages](./docs/guides/packages.md) |
| Deploy to a node | `jsrex deploy` and `jsrex deploy engine` |
| Operate the cloud graph | [API: cloud](./docs/api/cloud.md) |
| Store secrets | [API: secrets](./docs/api/secrets.md) |
| Build a desktop tool | [API: ui](./docs/api/ui.md) · [web](./docs/api/web.md) · [desktop](./docs/api/desktop.md) |
| Understand the design | [Contracts](./contracts.md) · [ADRs](./docs/internals/decisions.md) · [Prior art](./docs/internals/prior-art.md) |

The full map is in [`docs/README.md`](./docs/README.md). The API reference mirrors
the live `js/rt/` surface and is checked by `jsrex task docs/check-api`.

## What you get

| Area | Reality |
|---|---|
| **Signals** | Native cells + a per-thread update buffer. One CQ drain per tick, applied in one `batch()`, one effect flush. No EventEmitter cosplay. |
| **I/O** | `io_uring` with multishot accept/recv, a provided-buffer ring, fixed files and registered arenas. The HTTP request path and kernel payloads are zero-copy; WebSocket frames and client HTTP/2 DATA still copy. |
| **HTTP** | HTTP/1.1, in-house HTTP/2 (server and client) and h2c, HTTP/3 over the ring's UDP, TLS with SNI + hot cert reload + optional mTLS, SSE, streaming bodies, redirects/gzip/deflate, and a preware/middleware/postware pipeline. |
| **Durable objects** | `rt:cells` S0: open/wake, get/put/delete/scan, `commit(seq, cv)`, one-delta-per-commit `watch`, gap markers, atomic `snapshot`, `evict`, durable leases with an epoch floor and fenced writes. redb per cell, MVCC reads, crash-safe commits. |
| **WebSocket** | `ws://` and `wss://`, client and server, `permessage-deflate` (control frames stay uncompressed). |
| **Sockets & handoff** | Accepted TCP fds, bound UDP sockets, live TLS connections, upgraded ws/wss sockets, and parsed requests can move to a worker. Two explicit planes, no hidden global (ADR-0007). |
| **Workers** | Another runtime per OS thread; messages and state land as signals in the one tick, with shared buffers and socket/fd handoff. |
| **Web platform** | `crypto.subtle` (digest, HMAC, AES, HKDF, PBKDF2, ECDSA, Ed25519, X25519, RSA), `URL`/`URLPattern`, `Blob`/`File`/`FileReader`, `FormData`, `EventSource`, `AbortSignal`, `MessageChannel`, `navigator.locks`, streams with BYOB/`tee()`, and a headless DOM with real HTML5 tree construction. |
| **Child processes** | `rt:process`, Deno.Command-shaped: `output`/`status`/`spawn`, piping, `lines()`, text decoding, backpressure, `kill`, `AbortSignal`, `sh` tagged template. |
| **Desktop** | Clipboard, `open`, `notify` over X11/XDG portals with our own D-Bus client. **X11 is the API**; XWayland is the compatibility layer. |
| **Secrets** | `rt:secrets`: one AES-256-GCM store in `$JSREX_STATE_DIR`, master key wrapped by `systemd-creds`, the desktop keyring, or a 0600 file. |
| **Tooling** | REPL, in-loader JSX, network URL imports, `--inspect` CDP endpoint, registry-driven help and shell completion, one self-contained binary. |

Full detail, including the honest gaps, is in [`contracts.md`](./contracts.md),
[`docs/internals/decisions.md`](./docs/internals/decisions.md) and
[`docs/data/durable-objects.md`](./docs/data/durable-objects.md).

## Benchmarks

![HTTPS/h1 throughput: jsrex and Deno are at parity on 12-byte requests, jsrex leads Bun on 64 KiB uploads, Bun leads on static 1 MiB files; both are about twice Deno on bulk](./docs/benchmarks/bench-tls-rps.svg)

TLS h1, keep-alive, ECDSA P-256, `reusePort`, no CPU pinning: 16 server
processes on a 32-thread box, two client processes × eight threads, our own
`rt-bench` client, identical certificate, body and headers on every lane. Best of
three; every cell had zero errors.

The honest reading: **parity with Bun on throughput** — a small win on 64 KiB
uploads, a small loss on 1 MiB static GET and uploads. Against Deno the bulk
cells are **2.0–2.2×**, and jsrex uses **2.1–2.8× less CPU per request**.

The exact harness, the CPU/p99 charts, the rejected experiments and the caveats
live in [`docs/benchmarks/bench-tls.md`](./docs/benchmarks/bench-tls.md). The older
per-protocol matrix is in [`docs/benchmarks/benchmarks.md`](./docs/benchmarks/benchmarks.md).

## Layout

| Path | What |
|---|---|
| `crates/` | the engine and runtime crates; `rt-paths`, `rt-signals`, `rt-ring` and `rt-bus` are the base (`rt-cells` sits on `rt-paths`) |
| `js/rt/` | the frozen JS surface: `rt:std`, `rt:signals`, `rt:net`, `rt:cells`, … |
| `vendor/` | vendored Rust `h3` plus pinned JS: `signals-core`, `preact`, `preact-render-to-string`, `htm` |
| `docs/` | `guides/`, `data/`, `internals/`, `benchmarks/`, `api/` ([index](./docs/README.md)) |
| `tasks/` | repo tasks run by `jsrex task`: docs, size, release, soak and ops helpers |
| `scripts/bench/` | the cross-runtime benchmark harness |

Only `rt-core` registers ops with the engine. The JS surface reaches native code
only through `core.op(name, ...args)`. `rt-signals` may not depend on `rt-ring`:
the scheduler receives updates, it does not fetch them. The full architecture is
in [`contracts.md`](./contracts.md) §1.

## The gate

```sh
sh scripts/test.sh                                  # every Rust test binary, in parallel (~20 s)
cargo test -p rt-core --features engine             # the V8 engine suite (~18 s)
jsrex test 'js/test/**/*.smoke.js'                  # every JS surface suite (~1 s)
jsrex test 'js/test/fixtures/runner/*.test.*'       # runner conformance fixtures
jsrex task docs/check-api                            # API reference coverage
```

`scripts/test.sh` asks cargo for the same test binaries `cargo test` would build,
then runs them on a worker pool — cargo itself runs one binary at a time, which is
what made the suite slow. Pass `-p <crate>` to narrow it and `--filter <text>` to
pick tests. A clean build of every target takes ~35 s: the dev profile keeps line
tables only and drops debuginfo for dependencies (`Cargo.toml`). `.cargo/config.toml`
holds nothing but the engine test-thread ceiling — rustflags there would invalidate
the release fingerprint and turn the next release into a from-scratch LTO rebuild.
The full procedure and its budgets are in [`AGENTS.md`](./AGENTS.md) §5.

If you touch a file, its diagnostics are yours. Pre-existing failures are not an
excuse to leave the gate red.

## Status and limits

The backend/deploy path is the shipped product. Everything else either ships or
is a stated non-goal. The honest part:

- **Fleet.** Replication over HTTP, late-joiner snapshots and peer-first
  `commit({ peer })` ship. Automatic peer/node discovery, active health probing,
  a QUIC transport and any quorum/consensus do not. Cells evict and wake; parked
  sockets and migration-on-wake do not resume yet.
- **Copies.** Client-side HTTP/2 DATA and WebSocket frames still copy. Process
  `stdout`/`stderr` chunks are zero-copy arena views; one-shot `output()` and
  stdin staging copy by design. `request.forward` copies its body by design.
- **Protocol edges.** The h2 client reuses a connection sequentially (no
  multiplexing); `quicFetch` is handshake-per-request; HTTP/3 datagrams are
  blocked by the vendored `h3`.
- **Not in this release.** DOM layout/CSSOM, canvas/swapchain, `AudioWorklet`,
  `decodeAudioData`, production certificate lifecycle (rotation/CRL/OCSP),
  `RTCPeerConnection`, XDP/AF_XDP, a sandbox, resource quotas. Details are in
  [`contracts.md`](./contracts.md) §6.

## Things we are not doing

TypeScript, Node compatibility, a package manager, Windows, macOS,
Wayland-native desktop, a sandbox, resource quotas, a registry, a bundler, and a
dashboard for every noun. The reasoning — and the exact non-goals — is in
[`contracts.md`](./contracts.md) §6. If you want Node, Node is right there and
it is very good at being Node.

## Cost

Measured here (Linux, release with `lto = "thin"`, `codegen-units = 1`, stripped
for distribution). Single-machine numbers, not a guarantee.

| Build | Binary | Engine stack |
| --- | ---: | ---: |
| default (V8) | `~67.7 MiB` | 31.7 MiB — 46.8% of stripped, 51.9% of symbols |
| `--features quickjs` | `~27.0 MiB` | 1.4 MiB — 5.3% of stripped, 6.7% of symbols |

`~28 s` incremental build with a warm `target/`, `~10–12 ms` for
`jsrex eval "0"`. The default size is almost all engine; the QuickJS build swaps
it out and is 60.2% smaller ([per-crate split](./docs/benchmarks/size.md)).

![Release binary size: V8 versus QuickJS](./docs/benchmarks/size-compare.svg)

One chart, both builds: the engine is the delta. V8 and ICU are 31.7 MiB; the
QuickJS shim and QuickJS are 1.4 MiB, and everything above the engine is the
same code in both binaries. The two per-crate breakdowns are in
[the size page](./docs/benchmarks/size.md).

## Website

The homepage lives at <https://hakt0r.github.io/jsrex/> (`site/`). Publish it to
the `github` remote's `gh-pages` branch with `sh scripts/publish-site.sh`
(`--dry-run` stages the tree without pushing). GitHub Pages deploys from
`gh-pages` / root; `.github/workflows/pages.yml` republishes on changes to `site/`.

## License

MITNC-1.1. See [`LICENSE`](./LICENSE); vendored dependencies are attributed in
[`third-party-notices.md`](./third-party-notices.md).
