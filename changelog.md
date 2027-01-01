# Changelog

Newest first, one line per user-visible change. Rationale that matters after the
commit lives in [`docs/internals/decisions.md`](./docs/internals/decisions.md); measured numbers live
in [`docs/benchmarks/bench-tls.md`](./docs/benchmarks/bench-tls.md).

## 0.4.7 — in-memory eval and dmabuf capability

### CLI

- `jsrex eval` and the generated client/server bootstrap modules run from
memory instead of writing a temporary `.jsrex-eval-*.mjs` into the working
directory, so a killed process can no longer leave snippet files behind.
Relative imports still resolve against the current directory.

### GPU

- `adapter.info` now reports `dmabuf`, whether the Vulkan adapter can allocate
linear external-memory images and export them as Linux dma-bufs, queried
through `vkGetPhysicalDeviceImageFormatProperties2`. The dma-buf engine tests
skip adapters that cannot export, such as Lavapipe.

## 0.4.6 — structure events and unmap on destroy

### X11 server

- `StructureNotify` and `SubstructureNotify` events now carry the correct
`event` window id for each target (window for `StructureNotify`, parent for
`SubstructureNotify`) across create, destroy, map, unmap, configure, reparent
and circulate.
- Destroying a mapped top-level window emits `UnmapNotify` before
`DestroyNotify`, matching Xorg/Xvfb and unblocking clients such as `scrot -s`
that wait for both events.

## 0.4.5 — batched XRender glyph and fill draws

### X11 rendering

- XRender `CompositeGlyphs8/16/32` and mask-format-0 glyph runs now accumulate
glyph coverage into one mask upload and one composite draw per request when the
glyph boxes are disjoint and the blend is safe, falling back to per-glyph draws
otherwise. A reusable `mask_image` hook avoids allocating a mask image per run.
- XRender `FillRectangles` emits one triangle batch per request on GPU
renderers; software and depth-1 bitmap targets keep the existing fill path.

## 0.4.4 — nonblocking Unix receives keep descriptor readiness

### Network

- Unix stream and datagram nonblocking receives (`recvmsg({ timeout: 0 })` and
  datagram `recv({ timeout: 0 })`) now retire and drain any armed receive and
  probe with a nonblocking `MSG_PEEK`, so returning no data leaves no io_uring
  receive armed and `rt:os.waitAny` on the raw descriptor still observes later
  arrivals. Blocking receives also retire the armed receive on timeout while
  preserving queued data.

## 0.4.3 — X11 TCP adapter fallback

### Network

- `rt:x11` TCP displays connect through `rt:net` `tcp.connect` directly by
  default. An injected `tcp` adapter with `connect` is still honored and bound to
  the adapter; an adapter without `connect` falls back to `tcp.connect` instead
  of rejecting the connection.

## 0.4.2 — peer addresses and descriptor duplication

### Network and I/O

- `rt:net` stream sockets gained `peerAddress()`, resolving `{ host, port }` for
  an IP-connected stream and `null` for a Unix stream. It reads the accepted
  peer through `op_net_stream_peer_addr`; `rt:x11` DRI3 now duplicates
  descriptors through `rt:io.dupFd` instead of a native shim hook.
- `rt:io` gained `dupFd(fd)` (close-on-exec `F_DUPFD_CLOEXEC`) over
  `op_io_dup_fd`, so inherited descriptors can be duplicated without a native
  shim helper.

## 0.4.1 — raw TCP client connect and X11 client transport

### Network

- `rt:net` gained `tcp.connect({ host, port, timeout, signal, noDelay })` (also
  `tcp.connect(host, port, options)`), resolving to the same `TcpSocket` stream
  API as accepted connections: `sendmsg`, `recvmsg`, `peerCred`, `setNoDelay`,
  `closeFd`, `close`, and per-call `{ timeout, signal }`. Hostnames resolve
  through `rt-net`'s resolver; timeout and abort cancel the in-flight
  `Op::Connect` rather than polling. `rt-net-client` gained
  `UnixSocket::connect_tcp` with deadline and cancellation support.
- `rt:x11` now uses `rt:net`'s `unix` and `tcp` stream transports with
  `rt:os.waitAny` readiness waits and SCM_RIGHTS descriptor passing; the native
  syscall shim and TCP connect adapter requirement are gone. TCP displays use
  `tcp.connect` by default while Unix displays keep the socket path.

## 0.4.0 — raw stream listeners, datagrams and multi-fd wait

### Engine

- `rt-ring` `RecvMsgFd` now captures the peer/source name and `SCM_CREDENTIALS`
  alongside `SCM_RIGHTS`, with an `empty_ok` mode for zero-length datagrams.
  `rt_ring::net` gained Unix socket helpers (`UnixAddress::from_sockaddr`,
  `bind_unix`, `listen_fd`, `unix_local_address`, `unix_datagram_socket`,
  `set_pass_cred`, `peer_cred`, `set_nodelay`).
- `rt-net-client` gained raw `StreamListener` (Unix path/abstract and TCP, plus
  inherited-fd adoption), connected-stream `peer_cred` / `set_nodelay`, and
  `UnixDatagram` with source addresses and optional `SO_PASSCRED` credentials.
- `rt:net` gained `unix.listen` / `UnixListener`, `unix.dgram.bind` /
  `UnixDatagram`, `tcp.listen` / `TcpListener` / `TcpSocket`, and
  `UnixSocket.peerCred` / `setNoDelay` / `fd`. Raw stream sockets expose `.fd`
  for `rt:os.waitAny`. `recvmsg({ timeout: 0 })` and datagram `recv({ timeout: 0 })`
  check without blocking.

### OS and I/O

- `rt:os` gained `waitAny(fds, { timeout, signal })` over concurrent io_uring
  `POLL_ADD` waits, plus `kill(pid, signal)`, `uid()` and `gid()`.
- `rt:io` gained `writeFd(fd, data)` (partial-write safe) and `closeFd(fd)` for
  inherited descriptors.
- `rt:process` `Command` accepts `fds` and maps them to child descriptors
  `3..N`, preserving the environment and working-directory defaults.

## 0.3.0 — Unix socket message I/O

### Engine

- `rt_ring` gained `Op::SendMsgFd` and multishot `Op::RecvMsgFd` over dedicated
  provided buffers: `sendmsg`/`recvmsg` attach and return `SCM_RIGHTS`
  descriptors, with HUP, timeout and cancel handled by the reactor.
- `rt-net` owns connected Unix stream sockets (path and Linux abstract
  addresses) and performs their message I/O through io_uring, including
  descriptor passing; no external-fd adopter or readiness polling is required.

### Network

- `rt:net` gained `unix.connect(address)` and `UnixSocket.sendmsg` /
  `recvmsg` / `closeFd` / `close`, returning zero-copy payload views and
  caller-owned received descriptors ([docs/api/net.md](./docs/api/net.md)).

## 0.2.0 — raw-fd readiness

### Engine

- `op_ring_wait_fd(fd, events, multishot)` watches raw-fd readiness through
  io_uring `POLL_ADD`, one-shot or multishot, without consuming payload.

- A module whose platform libraries are absent (a GUI module on a headless
  server) is **unavailable**, not a broken install: the loader no longer prints
  a skip line for it. Genuine skips are reported once per process instead of once
  per runtime; set `JSREX_MODULES_VERBOSE=1` to see the unavailable entries too.
- `jsrex` builds with compute-only WebGPU on by default: `rt-cli`'s default
  features now include `gpu`, so `navigator.gpu` is always defined and resolves
  a Vulkan adapter through `wgpu`. Pass `--no-default-features --features
  headless` to keep `wgpu` out of a build.
- A QuickJS build ships as a second artifact: `cargo build --release -p rt-cli
  --no-default-features --features quickjs`. Same ops, same built-in JS, same
  loader — `deno_v8` swaps the backend underneath. 27.0 MiB stripped against
  67.7 MiB, no JIT, and not for untrusted input
  ([size.md](./docs/benchmarks/size.md), [ADR-0019](./docs/internals/decisions.md)).
- `CompressionStream`/`DecompressionStream` keep their native stream alive as
  long as either side of the transform is: the wrapper is no longer collected
  out from under an active pipe.
- The reactor's notification wait re-reads the completion queue in slices, so a
  completion that lands while no watcher is parked is no longer missed.

### Message bus

- `rt:bus` is a zero-copy message bus: one POSIX shared-memory segment per bus
  name, mapped by every runtime **and every process** of the same user. A
  publish copies its bytes once into a size-class block (256 B … 1 MiB); each
  subscriber builds a `Uint8Array` view over the same block
  ([docs/api/bus.md](./docs/api/bus.md)).
- Delivery lands on the runtime tick inside the same `batch()` as every other
  native source, and a subscription keeps its runtime alive and wakes it on
  arrival — no JS timer, no loop pin ([ADR-0018](./docs/internals/decisions.md)).
- `sharedSignal` byte values are stored in that segment: `sig.value` is a view
  over shared memory, valid until the name is rewritten, and fetching it no
  longer copies.
- `cargo bench -p rt-bus --bench fanout` measures one copy per publish at eight
  subscribers ([docs/benchmarks/bus.md](./docs/benchmarks/bus.md)).

### OS

- `rt:os` gained `waitFd(fd, events, { timeout, signal })` and `FD` readiness
  constants for externally opened fds ([docs/api/os.md](./docs/api/os.md)).

- `rt:os` gained `which(name)` and a `PATH` namespace of latent commands:
  `PATH.cp('src/', 'dst/')` builds an `rt:process` `Command` resolved on
  `PATH`, so `await PATH.cp('a', 'b').output()` reads like `cp a b`
  ([docs/api/os.md](./docs/api/os.md)).

### CLI

- `jsrex task [task] [args...]` runs a script from `./tasks`, the npm-scripts
  analogue: `jsrex task build` runs `tasks/build.js` with the trailing
  arguments forwarded, the suffix is optional, and `jsrex task` lists the
  available scripts.
- A task runs on the jsrex engine when it is `.js`/`.mjs` with no shebang; a
  shebang (or `.sh`/`.py`) runs it as a child of that interpreter.
- The repository's own helpers moved from `scripts/` to `tasks/`, so the docs,
  size, release, soak and ops commands are now `jsrex task <name>`. The
  cross-runtime benchmark harness remains in `scripts/bench/`.

### Tests

- `jsrex test` discovers `*.test.*`/`*.spec.*`, runs each file in its own
  process and schedules files across all cores. `--serial` is the only
  one-at-a-time mode, so tests are parallel by default without sharing module
  caches, mocks or globals ([docs/guides/test-runner.md](./docs/guides/test-runner.md)). Paths
  may be files, directories or quoted shell-style globs
  (`jsrex test 'js/test/**/*.smoke.js'`).
- The `js/test/**/*.smoke.js` suites run on `jsrex test`, so the JS tests no
  longer need Deno and the per-track smoke scripts are gone.
  `test:runner` exports a Node-assert-compatible `assert` facade for the
  migrated suites, and the runner fixtures cover the CLI itself
  (`jsrex test 'js/test/fixtures/runner/*.test.*'`).
- `test:runner` provides `describe`/`test`/`it` with `skip`/`only`/`todo`/
  `concurrent`, lifecycle hooks, `expect` with object diffs, spies and
  snapshots.
- `mock.module(specifier, factory)` is enforced by the module loader: calls are
  hoisted into a generated prelude, factories run before the graph links, and a
  proxy module replaces the URL. `importOriginal()` enables partial mocks;
  mocks never cross a file boundary.

### Certificates

- The ACME engine is a shared module, `rt:acme`: HTTP-01 (ephemeral listener or
  an existing webroot) and DNS-01 (a hook or in-process callbacks), staging and
  production separated by directory, one cache per `(directory, name set)`.
  `rt:dev` re-exports it, so `jsrex serve` and deployed nodes use one path.
- The gateway issues its own certificates through that engine. certbot,
  `issue.sh`, `install.sh`, `dns-check.sh`, `sync.js` and the certbot
  `renew.sh` are gone. The plan is `$JSREX_STATE_DIR/cloud/cert-plan.json`,
  generated by `cloud apply --certs`; the service compares live identity SANs
  and expiry, orders only when needed, installs atomically and prunes, keeps
  `TLS_DIR/fullchain.pem` and `key.pem` in sync from the default group, and
  `jsrex-cert-renew.timer` runs the daily pass without a second code path.
  DNS-01 is an in-process provider over the `dnsrex` control API, so the shell
  and Python hook is gone too.

### HTTP/S

- `rt:gateway` composes a deploy node in one call: `deployServe` with the cert
  store, HTTP/3 over the same handler, the ACME/redirect HTTP front, static
  `sites`, the headscale `control` site, `/_health` + `/_cloud`, and the
  fallback. The gateway apps are now short configs;
  the per-node helpers (`http.js`, `front.js`, `files.js`, `control.js`,
  `quic-front.js`, `run.sh`) are gone.

- HTTP/2 responses with a `file()` body (for example `staticHandler` behind
  `jsrex serve --https`) now send the file bytes; the descriptor's file path had
  been ignored on the h2 path, producing headers with an empty body.

### CLI

- `jsrex serve [entry]` runs a module (or serves a directory) as a dev server.
  One TLS provider model (`off | local | acme | cert`): `--https` is the local
  CA, `--acme` is ACME (HTTP-01, DNS-01 with a hook), `--cert/--key` is
  explicit. `--trust/--untrust` manage the local CA in the NSS store; a
  `.jsrex.json` `serve` section supplies defaults. ACME caches are keyed by
  directory and renew on a 30-day window; `--renew` forces a reissue. The same
  surface is `rt:dev`. Dev certificates are cached in the XDG state directory;
  production certs and SNI hot reload are unchanged.
- `jsrex compile <entry>` appends the entry and its statically reachable
  modules to a copy of the running binary and records the entry point. Vendored
  packages and non-code assets are kept; unreachable app modules are dropped.
  The payload reuses the embedded `js/rt` + `vendor` table, so a compiled
  program has no runtime directory and nothing is extracted.
- `rt:compile` exposes the same builder to JS: `addBlob`, `addFile`, `addDir`,
  `compile`. `addDir` accepts a `FileSystemDirectoryHandle`, a `Map`, or a plain
  object; the recorded import map travels with the bundle. `readBlob`/`readText`
  read embedded files back at runtime.
- `jsrex deploy engine` replaces the fleet shell deploy: it selects nodes and
  runtime facts from the cloud graph, merges the local `nodes.json` transport
  (`ssh`, keys, `remote_jsrex`), builds once per architecture from a clean
  `--ref`, and installs over SSH with an optional health probe. Dry runs print
  the plan; `jsrex task sync-runtime` is now a thin wrapper over it.

- `jsrex health`, `status` and `attach` work on any deploy node: `deployServe`
  serves the probe control plane by default (`diagnostics: false` turns it off),
  the deploy handle's control endpoint dispatches probe requests instead of
  parsing them as bundles, and probes mount ahead of host catch-all routes.
  Deploy tokens minted by the CLI now carry the `diag` capability; refresh an
  older stored token with `jsrex token refresh <node> --kind deploy`.

- Command parsing, `--help`, and `jsrex complete` are projections of one registry
  (`crates/rt-cli/src/registry/`). The router picks the longest command path or
  alias and validates flags, positionals, defaults, enums, numbers,
  repeatability, conflicts and required fields; `main` dispatches on the
  registry handler, so there is no second flag list to drift.
- `--help` works anywhere in a command (`jsrex cloud apply --help`). Unknown
  commands and flags suggest the nearest match, including a partial path.
- A Rust `Context` resolver reads `.jsrex.json`, `nodes.json` and `tokens.json`
  metadata once: node/alias/default precedence, `--to`, operation roots, project
  `app`/`host`/`dir`/`entry`, and token scope/expiry. Secret values still resolve
  at runtime and never enter a generated bootstrap file.
- `.jsrex.json` accepts `app`, `host`, `dir` and `entry` alongside `node` and
  `projects`; secret keys stay rejected.
- `jsrex help [command|object]` offers human text, `--json` (stable schema),
  `--markdown` and `--advanced`. Help and completion are pure Rust and never boot
  the engine.
- `jsrex complete bash|zsh|fish` prints shell glue;
  `complete --line BUFFER --point N` completes commands, flags, enums, node
  names, secret names, apps and paths from the same registry.

### HTTP/S

- kTLS is the default and **adaptive**: rustls keeps the handshake and small
  records, the kernel takes over once a body or response reaches 16–32 KiB.
  `config.json` `tls.ktls: "eager"` installs at handshake; `tls.ktls: "off"`
  pins rustls. See
  [ADR-0016](./docs/internals/decisions.md#adr-0016-ktls-is-installed-adaptively-whole-request-bodies-cross-as-arena-views).
- kTLS RX switches to a plain 128 KiB `recv` while a ≥32 KiB body is in flight
  so the kernel can pack several records per completion. `config.json`
  `tls.ktlsRx` pins the mode.
- Whole request bodies are copied once into a server arena and handed to V8 as
  `Uint8Array` views over the cached arena `ArrayBuffer`; the per-request V8
  backing store is gone. Bodies larger than a slot keep the owned path. The
  view is valid until the response is submitted.
- Responses leave JS as one flat pooled `Uint8Array`; `op_http_respond` decodes
  it in place, and `Server::respond_wire` writes an ordinary HTTP/1.1 response
  into the transmit arena without allocating. SSE, streamed/file bodies,
  `bodyRef` and HTTP/2 keep the descriptor path.
- Static file bodies on kTLS HTTP/1.1 use `sendfile`; the pump loops until the
  socket backpressures instead of spreading a 1 MiB body over several ticks.
- Arenas grow (up to four chunks each) instead of shedding load; only the cap
  closes a connection. Arena base addresses are cached at registration, so the
  receive and response paths no longer clone an `Arc<Reactor>` and lock it per
  request.
- Per-response costs: a response batch is applied in place, the rustls record
  path stopped zeroing two throwaway buffers, the serializer scans headers once,
  header validation is a code-unit scan, and a drain skips the watched-op lock
  when nothing is watched.
- The tick is two-phase (dispatch, one microtask turn, respond), and a tick
  costs one `io_uring_enter` rather than two. A handler that settles without a
  new event answers in the same tick.
- Accepted sockets get `TCP_NODELAY`; AES-128-GCM is first in the cipher order;
  `serve({ threads: N })` workers share one TLS ticket key so resumption works
  across workers.
- `config.json` `engine.v8Flags` applies extra V8 flags before V8 starts.

### Runtime

- `op_core_wait` now also reports whether anything is left to pump; `op_core_idle`
  is gone. The drain stays in `__jsrexTick` so a module can drive a tick by hand.
- The binary uses mimalloc with symbol override, and disables mimalloc's
  per-arena virtual reservation so one process per core does not exhaust memory.
  `rt-bench` keeps the system allocator.

### Benchmarks

- `rt-bench` speaks TLS and reports rps, p50/p99, the established load and the
  measured window; the harness charges CPU only inside that window. It also
  refuses cells whose load generator failed.
- Same-workload TLS/h1 geometry (16 server processes, 32-thread host): parity
  with Bun on 12-byte and 1 MiB uploads, a small loss on 1 MiB static GET, and
  roughly 2× Deno on bulk. Tables, charts, method and rejected experiments:
  [`docs/benchmarks/bench-tls.md`](./docs/benchmarks/bench-tls.md).

### Storage

- Durable cells store state in one `cell.redb` (redb 5.0.1) instead of the
  bespoke `log.bin`/`snapshot.bin` engine. Crash safety is page-level; commits
  stay `Durability::Immediate`. The `Cell` API, commit deltas, watch cursors,
  leases/fencing, `LOCK` semantics and the `JSEXSEG`/`JSEXSNAP` wire formats are
  unchanged. A legacy-only `log.bin` cell is imported once on open and left in
  place for rollback.
- SQL cells (`OpenOptions { engine: Engine::Sql }`) are one `cell.sqlite` per
  cell, with `sql_migrate`, `sql_batch` and `sql_query`, a `JSEXSQLSNAP`
  snapshot, and the same lease/fencing rules. The `sqlite` cargo feature is
  enabled by the engine profile, and the JS surface selects a SQL cell with
  `cells.open({ engine: 'sql' })`. See
  [ADR-0015](./docs/internals/decisions.md#adr-0015-sql-cells-replicate-per-commit-sqlite-session-changesets-migrations-ship-as-sql-text).
- `rt:cells` holds an exclusive `flock` on `cells/<class>/<id>/LOCK` for a
  dir-backed cell's lifetime; a second process gets `WouldBlock` naming the
  holder. `memory: true` cells take no lock; NFS is unsupported.
- `cells.open({ fenced: true })` makes every commit require the live lease.
  Missing credentials are `InvalidInput`; a stale or foreign lease is
  `PermissionDenied`.
- A failed write transaction leaves the cell unchanged and keeps pending writes
  for a retry. A cell whose compaction cannot complete is poisoned: reads work,
  durable writes return the reason, and only a reopen recovers.

## 0.1.0 — first release

A reactive JavaScript runtime for Linux backends and desktop tools. Everything
that keeps happening is a signal; promises remain for things that happen once.

### Runtime

- One `io_uring` ring per runtime thread: multishot accept/recv, provided-buffer
  ring, fixed files and registered arenas.
- Kernel payloads reach V8 as `Uint8Array` views over arena memory on the HTTP
  request path. WebSocket frames, process stdout, h2 client DATA and the
  EventSource parser still copy.
- One completion-queue drain per tick, applied as one signal batch and one
  effect flush.
- Headless and desktop build profiles; desktop gates GPU, audio, webview and
  clipboard dependencies.

### Platform

- HTTP/1.1, in-house HTTP/2 (server and client) and h2c, HTTP/3 with dynamic
  QPACK, TLS with SNI and hot certificate reload, and optional mTLS.
- Request bodies stream on `rt:http` and `rt:net`; `bytes()` collects when
  nothing streamed. QUIC migration and 0-RTT ship.
- Streaming `fetch` with redirects and gzip/deflate, SSE, `WebSocket` (client
  and server, `permessage-deflate`, `wss://`).
- Workers with signal messaging, shared buffers, cross-runtime shared signals,
  and descriptor/state-plane handoff of live sockets and parsed requests.
- `rt:cells` S0: durable cells, snapshots, `commit(seq, cv)`, delta watch,
  durable leases with an epoch floor and fenced writes, replication primitives
  (`export`/`apply`, `createReplicator`, peer-first `commit`), retry/backoff and
  late-joiner snapshot transfer.
- Deploy: a `JSRX1` bundle, a push endpoint, hot-swapped worker apps behind a
  router, and a `jsrex deploy` CLI. No package manager, no bundler. Guard state
  is opt-in shared through `createCellGuardStore()`; app-table writes are
  lease-fenced; placement is deterministic and opt-in; probes unmount on TTL,
  `once` or `close()`.
- Deploy auth: Ed25519 JWTs with host scopes, mandatory `exp`, `iss`/`aud`
  checks, `kid` rotation, `keygen`/`token`, and `--token-file`/`--token-env`.
- Child processes, `rt:io`, `rt:os`, WebCrypto, streams, compression,
  `URL`/`URLPattern`, `Blob`/`File`, `FormData`, `EventTarget`, storage,
  `MessageChannel`/`BroadcastChannel`, `navigator.locks`, headless DOM.
- Desktop: compute WebGPU, Web Audio through PipeWire, STUN/UDP TURN,
  clipboard/open/notify over X11 and XDG portals.

### Tooling

- REPL, in-loader JSX, network URL imports, `--inspect` CDP endpoint, and one
  self-contained `jsrex` binary.
- Protocol benchmarks for h1, h2c, HTTPS/ALPN h2 and HTTP/3.

### Known limits

- `Blob`/`FormData`/`ReadableStream` request-body constructors are rejected, and
  `request.forward`/proxy request bodies stay buffered.
- WebSocket frames and client-side HTTP/2 DATA still copy.
- `rt:cells` has no automatic peer discovery/consensus, QUIC transport or
  hibernating sockets.
- The HTTP/2 client is sequential per connection; HTTP/3 is
  handshake-per-request. Placement has no discovery or active health probe.
- The DOM is a headless subset: no layout, CSSOM or full `NodeList` semantics.
- XDP/AF_XDP is design-only. X11 is the desktop API; XWayland is the
  compatibility layer.
