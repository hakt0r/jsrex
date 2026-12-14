# jsrex documentation

One runtime, one docs tree, six scopes. Guides teach a task, `api/` answers
"what does this import do", `internals/` explains why, and `benchmarks/` shows
the measurements. Every page links to the code it documents.

**New here?** Read [Getting started](./getting-started.md), then keep the
[API reference](./api/README.md) open in a second tab.

---

## What lives where

| Folder | Scope | Start with |
| --- | --- | --- |
| [`guides/`](./guides/README.md) | Day-to-day app building: config, packages, HTTP, TLS, tests, services | [Streaming](./guides/streaming.md) |
| [`deploy/`](./deploy/README.md) | Shipping and operating: nodes, tokens, cloud graph, probes, secrets | [Deploy](./deploy/deploy.md) |
| [`data/`](./data/README.md) | Durable state: cells, object store, the admin console | [Durable objects](./data/durable-objects.md) |
| [`internals/`](./internals/README.md) | The decisions and invariants behind the runtime | [Decision log](./internals/decisions.md) |
| [`benchmarks/`](./benchmarks/README.md) | Measurements, method and caveats | [TLS/h1 benchmark](./benchmarks/bench-tls.md) |
| [`api/`](./api/) | One page per built-in module | [API index](./api/README.md) |

## Start here

| Page | What it covers |
| --- | --- |
| [Getting started](./getting-started.md) | Build, run, first server, first tests, first deploy |
| [API reference](./api/README.md) | Every `rt:` module, grouped by task |
| [Configuration](./guides/config.md) | The two roots, `config.json`, per-app sections |
| [Dev server](./guides/dev-server.md) | `jsrex serve --watch`, local CA, static fallback |
| [Packages](./guides/packages.md) | `jsrex add` / `jsrex rm`, vendor layout, custom registries |

## Guides — building an app

### HTTP and streaming

- [Streaming](./guides/streaming.md) — response bodies, request bodies, backpressure
- [Middleware](./guides/middleware.md) — preware → middleware → postware
- [TLS](./guides/tls.md) — one listener, SNI identities, per-host certificates
- [WebSocket & handoff](./api/net.md#websocket) — client, server, moving sockets
- [HTTP/3](./api/quic.md) — `rt:quic` over the ring

### Runtime, config and tooling

- [Configuration](./guides/config.md) — roots, `config.json`, resolution order
- [App configuration](./guides/app-config.md) — per-app config sections
- [Packages](./guides/packages.md) — vendoring without a package manager
- [Test runner](./guides/test-runner.md) — fixtures, sizes, reporters, snapshots
- [Tasks](./guides/tasks.md) — `jsrex task` and the `tasks/` directory
- [Services](./guides/service.md) — `rt:service` and systemd units
- [Dev server](./guides/dev-server.md) — `--watch`, local CA, static fallback

## Deploy — shipping and operating

- [Deploy](./deploy/deploy.md) — bundles, tokens, routes, rolling replacement
- [Node setup](./deploy/node-setup.md) — stand up a node
- [CLI nodes and tokens](./deploy/cli-config.md) — `jsrex node`, `jsrex token`
- [Cloud configuration](./deploy/cloud-config.md) — the graph, `apply`, `explain`
- [Cloud contracts](./deploy/cloud-contracts.md) — the v1 wire contracts
- [Probes](./deploy/probes.md) — health, readiness and status
- [Secrets](./deploy/secrets.md) — the encrypted store

## Data — durable state

- [Durable objects](./data/durable-objects.md) — the `rt:cells` runtime design
- [Store](./data/store.md) — buckets, keys, content-addressed blobs
- [Cell administration](./data/cell-admin.md) — the gated console

## Internals — why it looks like this

- [Decision log](./internals/decisions.md) — the ADRs
- [Contracts](../contracts.md) — crate names, op naming, the JS module surface,
  batch-per-drain, version pins
- [Prior art](./internals/prior-art.md) — delta → femta → femta-go, and what we borrowed
- [Reactivity audit](./internals/reactivity-audit.md) — what is a signal and what is not
- [io_uring safety](./internals/uring-safety.md) — completion safety invariants
- [Modules](./internals/modules.md) — every `rt:` module, its ops and its measured cost
- [Decoupling](./internals/module-split.md) — how a capability becomes a module
- [Security](../security.md) — the trust model

## Benchmarks

- [Benchmarks](./benchmarks/benchmarks.md) — the per-protocol matrix
- [TLS/h1 benchmark](./benchmarks/bench-tls.md) — method and supporting numbers

## API reference

The reference mirrors the built-in modules one-for-one. Each page lists the
exports, their shapes, and a runnable example.

| Group | Modules |
| --- | --- |
| Runtime | [`rt:std`](./api/std.md) · [`rt:signals`](./api/signals.md) · [`rt:io`](./api/io.md) · [`rt:os`](./api/os.md) · [`rt:auth`](./api/auth.md) · [`config`](./api/config.md) · [`paths`](./api/paths.md) |
| Processes & concurrency | [`rt:process`](./api/process.md) · [`rt:async`](./api/async.md) · [`rt:workers`](./api/workers.md) · [`rt:bus`](./api/bus.md) · [`rt:ffi`](./api/ffi.md) |
| Network | [`rt:net`](./api/net.md) · [`rt:http`](./api/http.md) · [`rt:quic`](./api/quic.md) · [`rt:stun`](./api/stun.md) · [`rt:turn`](./api/turn.md) · [`rt:acme`](./api/acme.md) |
| Data | [`rt:cells`](./api/cells.md) · [`rt:apps`](./api/apps.md) · [`rt:cloud`](./api/cloud.md) · [`rt:dns`](./api/dns.md) · [`rt:secrets`](./api/secrets.md) |
| Deploy | [`rt:deploy`](./api/deploy.md) · [`rt:gateway`](./api/gateway.md) · [`rt:service`](./api/service.md) · [`rt:systemd`](./api/systemd.md) · [`rt:dev`](./api/dev.md) · [`rt:compile`](./api/compile.md) |
| Frontend & desktop | [`rt:ui`](./api/ui.md) · [`rt:desktop`](./api/desktop.md) · [`rt:gpui`](./api/gpui.md) · [`rt:x11`](./api/x11.md) · [`rt:jsx`](./api/jsx.md) · [Web globals](./api/web.md) · [GPU](./api/gpu.md) · [Audio](./api/audio.md) |
| Tooling | [`test:runner`](./api/test-runner.md) · [`rt:repl`](./api/repl.md) · [`rt:global`](./api/global.md) · [`rt:serve`](./api/serve.md) · [`rt:mcp`](./api/mcp.md) |

## Writing docs

- One page, one job. Put the file in the scope that matches the reader's task.
- One page, one concern: a guide stays in `guides/`, `deploy/`, `data/` or
  `internals/`; reference material goes in `api/`.
- Put the runnable example first, the caveat second.
- Link to the source file rather than restating it.
- API pages are checked: `jsrex task docs/check-api` fails when a
  `js/rt/*.js` module has no `docs/api/<module>.md` page or when a relative link
  is broken, and warns about exports a page does not mention. Run it before you
  send a docs change.
- Relative links only. No absolute GitHub URLs inside the tree.
