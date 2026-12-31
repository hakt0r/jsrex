# jsrex contracts

> Frozen at Hour 0–2. Changing anything here is a deliberate act, not a
> side-effect of writing code. If a change is needed, edit this file first,
> then the code, then the smoke tests.

## 1. Workspace

Crates live under `crates/`:

| Crate | Track | Owns |
|---|---|---|
| `rt-paths` | — | the config and state roots (`JSREX_CONFIG_DIR`, `JSREX_STATE_DIR`) |
| `rt-core` | A | `JsRuntime` embedding, ESM loader (URL imports + import map), `run`, REPL, console, timers, test runner, `op_core_*`/`op_test_*` |
| `rt-ring` | B | the io_uring reactor, one ring per runtime thread, all `op_ring_*` |
| `rt-signals` | C | native cells, update buffer, batch-per-drain scheduler, reactive resources, all `op_sig_*` |
| `rt-bus` | N | the zero-copy message bus: one POSIX shared-memory segment, `op_bus_*` |
| `rt-cells` | S | durable cells: redb-backed KV, MVCC reads, commit deltas, watch cursors, leases/fencing, all `op_cell_*` (depends on `rt-paths`) |
| `rt-net` | D | HTTP/1.1 server (incl. chunked request decode) + `fetch` + Web APIs + SSE bridge, `op_net_*` |
| `rt-http` | K | HTTP/S over the ring: `rustls` TLS (SNI, mTLS), HTTPS server + `fetch`, `op_http_*` |
| `rt-quic` | K | HTTP/3 over the ring: `quinn-proto` + `h3` (never `quinn`/tokio socket), `op_quic_*` |
| `rt-io` | E | fs + `fileSignal` (inotify) + `envSignal`, `op_io_*` |
| `rt-secrets` | — | AES-256-GCM secret store, provider backends (systemd-creds, desktop keyring, file, plaintext), `op_secret_*` |
| `rt-os` | F | `timeSignal`, `procSignal` (pidfd), OS signals, metrics, `op_os_*` |
| `rt-async` | G | structured concurrency: `join`, `waitGroup`, `semaphore`, `op_async_*` |
| `rt-workers` | H | worker threads + message passing, `op_worker_*` |
| `rt-ffi` | I | `dlopen` FFI, `op_ffi_*` |
| `rt-auth` | — | Linux-PAM authentication and logind sessions via `dlopen`, `op_auth_*` |
| `rt-systemd` | — | systemd `sd_notify`, manager status and unit control over the system bus, `op_systemd_*` |
| `rt-fcgi` | — | FastCGI client over a Unix socket, `op_fcgi_*` |
| `rt-ui` | J | Preact/htm/SSR, WebKitGTK webview, packaging, `op_ui_*` |
| `rt-gpu` | L | compute-only WebGPU over `wgpu`, `op_gpu_*` (desktop profile) |
| `rt-gfx` | — | native window/3D over wgpu, `op_gfx_*` |
| `rt-audio` | M | Web Audio DSP + PipeWire/Pulse output via `cpal`, `op_audio_*` (desktop profile) |
| `rt-stun` | N | STUN (RFC 5389) and UDP TURN (RFC 5766), `op_stun_*`/`op_turn_*` (headless) |
| `rt-cli` | — | the `jsrex` binary: command registry, `help`/`complete`, deploy/cloud/node/token commands |
| `rt-bench` | — | io_uring HTTP/1.1 load generator (the benchmark client) |
| `rt-bless` | — | setuid helper that grants `cap_net_bind_service` to the user's binary |
| `dnsrex` | — | authoritative DNS sidecar with cells replication (its own workspace, `crates/dnsrex`) |

Build profiles: **`headless`** (`engine` + `stun`) is the server/queue runtime;
**`desktop`** adds `gpu`, `audio`, `rt-os/desktop` and the CLI adds `rt-ui/webview`.
`cargo build -p rt-cli` is headless; `--features desktop` is the full build.
The low-level `engine`/`gpu`/`audio`/`stun` features remain individually
selectable for tests.

Dependency direction is one-way and acyclic. `rt-paths`, `rt-signals`,
`rt-ring` and `rt-bus` are the base layers and depend on no other internal
crate; `rt-cells` sits on `rt-paths`.

```
rt-paths   rt-signals   rt-ring   rt-bus        (base — no internal deps)
    │           │          │
    ▼           ▼          ▼
 rt-cells    rt-net   rt-io   rt-secrets   rt-os   rt-async   rt-ffi   rt-fcgi
                 │
                 ▼
             rt-http   rt-quic                       (Track K)
                 │
                 ▼
              rt-core                              (embeds the engine, registers every op)
                 │
                 ▼
             rt-workers                            (worker threads)

rt-ui is independent of rt-core. rt-cli composes rt-core, rt-workers and rt-ui.
```

`rt-http` sits above `rt-net` (it reuses its parser/serializer/SSE in place over
the arena) and is engine-free like every other API crate. TLS is `rustls` — a
transport-agnostic byte-stream state machine — so no `hyper` and no tokio
socket ever enters the data path (ADR-0001).

`rt-quic` sits beside `rt-http`, above `rt-ring`'s UDP ops directly, and is
engine-free like every other API crate. HTTP/3 is `quinn-proto` (the pure,
runtime-free QUIC state machine) plus `h3` (framing + QPACK); the full `quinn`
crate (which owns a tokio UDP socket) and `quinn-udp` are **never** in the data
path — we drive `quinn-proto` over `rt-ring`'s `RecvMsg`/`SendTo`/`Timeout`
ourselves (ADR-0004).

`rt-signals` may not depend on `rt-ring`; the scheduler receives updates, it
does not fetch them.

## 2. Op naming

Native ops are a single flat namespace prefixed by owner. The prefix is
mandatory and frozen:

- **`op_ring_*`** — io_uring reactor (`rt-ring`).
- **`op_sig_*`** — signal cells and the update buffer (`rt-signals`).
- **`op_bus_*`** — the zero-copy message bus (`rt-bus`): open/join/leave,
  subscribe/unsubscribe, publish, the once-per-tick drain, release and stats.
  Payloads are byte ranges in one process-wide arena; JS holds views.
- **`op_cell_*`** — durable cells: open/get/put/delete/scan/scan_page/stat/
  list/commit/watch/drain/snapshot/evict/close/quarantine, the admin surface
  `op_cell_destroy`, `op_cell_restore`, `op_cell_trash`, `op_cell_purge`,
  `op_cell_history`, the streaming apply `op_cell_apply_path`, the admin
  compare-and-swap `op_cell_replace_snapshot`, plus the SQL surface
  `op_cell_sql_batch`, `op_cell_sql_query`, `op_cell_sql_migrate` (`rt-cells`).
- **`op_gpu_*`** — compute-only WebGPU (`rt-gpu`, desktop).
- **`op_gfx_*`** — native window, 3D renderer and input (`rt-gfx`).
- **`op_audio_*`** — Web Audio graph and output (`rt-audio`, desktop).
- **`op_stun_*`** / **`op_turn_*`** — STUN and UDP TURN (`rt-stun`, headless).
- **`op_core_*`** — engine and loop (`rt-core`), including
  `op_core_compile_bundle` for the standalone builder,
  `op_core_dev_local_cert` / `op_core_dev_csr` for the dev CA, and
  `op_core_tokenize_open` / `_encode` / `_close` for character offsets from a
  `tokenizer.json` (the JS tokenizers expose none).
- **`op_test_*`** — test-runner support (`rt-core`): mock registration and
  resolution for the loader, the finished JSON report, and snapshot files.
  Only a `jsrex test` worker calls them.
- **`op_net_*`** — networking and Web APIs (`rt-net`).
- **`op_http_*`** — HTTP/S over the ring, TLS via `rustls` (`rt-http`, Track K).
- **`op_quic_*`** — HTTP/3 over the ring, `quinn-proto` + `h3` (`rt-quic`, Track K).
- **`op_io_*`** — filesystem and environment (`rt-io`): open/read/write/stat/
  readDir/readFile/writeFile, plus the control-plane `op_io_mkdir`,
  `op_io_chmod`, `op_io_rename`, `op_io_append_file`, `op_io_remove`,
  `op_io_env`.
- **`op_secret_*`** — encrypted secret storage (`rt-secrets`): info/list/get/
  set/remove/migrate. Values live in `$JSREX_STATE_DIR/secrets.json` (0600);
  the master key is wrapped by `systemd-creds`, the desktop keyring, or a 0600
  file. `plaintext` is opt-in only.
- **`op_os_*`** — time, processes, OS signals, metrics, script arguments (`rt-os`).
- **`op_async_*`** — structured concurrency (`rt-async`).
- **`op_worker_*`** — workers (`rt-workers`).
- **`op_ffi_*`** — FFI (`rt-ffi`).
- **`op_auth_*`** — Linux-PAM authentication and sessions (`rt-auth`):
  `op_auth_probe`, `op_auth_verify`, `op_auth_session_open`,
  `op_auth_session_close`. `libpam` is opened with `dlopen`, never linked; a
  denied password is a value, not an exception.
- **`op_systemd_*`** — systemd and logind integration (`rt-systemd`):
  `op_systemd_probe`, `op_systemd_notify`, `op_systemd_status`,
  `op_systemd_unit_start`, `op_systemd_unit_stop`, `op_systemd_unit_restart`,
  `op_systemd_units`, `op_systemd_unit_property`, `op_systemd_sessions`,
  `op_systemd_can`, `op_systemd_power`. Notify writes `$NOTIFY_SOCKET`
  (filesystem or Linux abstract); status, unit listing/property reads, logind
  sessions and power actions are one-shot system-bus calls through `rt-os`'s
  in-tree D-Bus client, so no D-Bus crate is added. `op_systemd_unit_property`
  converts the decoded variant to a plain JSON value (or `null` for an unknown
  property) — the D-Bus `Value` enum never reaches JS.
- **`op_fcgi_*`** — FastCGI client (`rt-fcgi`).
- **`op_ui_*`** — UI (`rt-ui`).

A crate owns the prefix matching its track and never uses another's. Anything
that touches the kernel still goes through `op_ring_*` underneath. The batch
rule in §4 applies to every prefix: native sources never wake JS one event at a
time.

### `op_ring_*` (frozen set for v0)

```
op_ring_openat   op_ring_read     op_ring_write    op_ring_statx
op_ring_accept   op_ring_recv     op_ring_send     op_ring_connect
op_ring_timeout  op_ring_cancel   op_ring_wait_fd  op_ring_drain
```

`accept` is multishot; socket `recv`/`send` use provided buffer rings.
`op_ring_wait_fd(fd, events, multishot)` watches raw-fd readiness through
io_uring `POLL_ADD` without consuming payload. Everything else is a single-shot
submission. `op_ring_drain` is the once-per-tick entry point described in §4.

Terminology: our own identifiers say **drain**, not the `p`-word used by
`poll(2)`/io_uring readiness. "Drain" names exactly what the tick does and
matches the protocol in §4; it also avoids a token some content filters
false-positive on. Upstream API names (`io::ErrorKind`, deno_core's
`PollEventLoopOptions`) are left as-is.

### `op_sig_*` (frozen set for v0)

```
op_sig_drain       # apply the drained update buffer inside one batch()
op_sig_cell_read   # cheap read of a native cell's current value
op_sig_watch       # register interest in a source -> cell
op_sig_unwatch     # drop interest (scope disposal)
op_sig_metrics     # snapshot of runtime metrics as cells
op_sig_shared_open # join/create a process-wide shared signal, mirror it locally
op_sig_shared_write # write a shared signal for every runtime of the process
op_sig_shared_open_bytes  # join/create a process-wide byte-string shared signal
op_sig_shared_write_bytes # write a byte-string shared signal for every runtime
```

## 3. JS surface

ESM only. Two built-in modules are frozen for v0:

```js
// rt:signals
import { signal, computed, effect, batch } from 'rt:signals'
```

```js
// rt:std — the headline surface
import { serve, fileSignal, envSignal, timeSignal, procSignal,
         computed, effect, batch } from 'rt:std'
```

```js
// rt:compile — assemble a standalone executable
import { addBlob, addFile, addDir, compile, readBlob, readText } from 'rt:compile'
```

```js
// rt:acme — certificate issuance shared by dev servers and deploy nodes
import { acmeCertificate, challengeType, webrootProvider } from 'rt:acme'
```

```js
// rt:dns — the authoritative-DNS control plane (control, DNS-01, replication)
import { createControl, loadReplicas, createProvider, dnsMismatches,
         startReplication } from 'rt:dns'
```

```js
// rt:dev — the `jsrex serve` API (providers, local CA, dev listener)
import { createDevServer, localCertificate, trustLocalCa, untrustLocalCa } from 'rt:dev'
```

```js
// rt:service — canonical systemd unit descriptions (user and system scope)
import { service, run_cli, render_unit, escape_unit_name } from 'rt:service'
```

```js
// rt:pubsub — WebSocket query/response and topic fan-out for live apps
import { createPubSub } from 'rt:pubsub'
```

Rules:

- No `EventEmitter`, no callback-as-primary-API anywhere in the standard
  library. If it changes over time it is a signal; if it happens once it is a
  promise.
- Effects live in a scope tied to an `AbortSignal`. Ending the scope disposes
  everything inside it.
- Derived state is lazy: a `computed` that nothing is watching does not run.
- `html` is a plain tagged template (htm) — the zero-transform path. `.jsx` is also first-class with **no external build step**: JSX is transformed *inside the runtime's ESM loader* before V8 sees the source (ADR-0003), using the **automatic runtime** — the loader emits `import { jsx as _jsx, jsxs as _jsxs, Fragment as _Fragment } from 'rt:ui/jsx-runtime'`. `.jsx` files only; an extensionless `./App` or a missing `./App.js` resolves to `App.jsx`. TypeScript syntax is a hard error (no type stripping). `rt:jsx` exposes the same transform to app code that serves `.jsx` to a browser (`transform(source, name, importSource)`), where `importSource` replaces the automatic runtime prefix.
- The only JS↔native bridge is `core.op(name, ...args)`, returning a value or a
  promise. JS never sees a raw fd, pointer, or native handle. Event-shaped
  sources never call back one at a time; they land as signal updates under the
  batch rule (§4).

Source of truth for the surface is `js/rt/`. `rt:signals` maps to
`js/rt/signals.js`; `rt:std` maps to `js/rt/std.js`; `rt:compile` maps to
`js/rt/compile.js`; `rt:dev` maps to `js/rt/dev.js`; `rt:acme` maps to
`js/rt/acme.js`; `rt:dns` maps to `js/rt/dns.js`; `rt:service` maps to
`js/rt/service.js`; `rt:pubsub` maps to `js/rt/pubsub.js`. `rt:dev` re-exports `acmeCertificate` so a dev server and a
deploy node share one issuance path. The loader resolution from the `rt:`
scheme to those files is a Track A concern.

The test runner is the one built-in under the `test:` scheme:

```js
// test:runner
import { describe, test, it, expect, beforeEach, afterEach, beforeAll,
         afterAll, fn, spyOn, mock, assert } from 'test:runner'
```

`test:runner` maps to `js/rt/test/runner.js`. `mock.module(specifier, factory)`
is enforced at the loader, not by a JS shim: the runtime lifts the call into a
prelude that runs before the test's import graph is linked, registers the
factory's export names with `op_test_mock_register`, and serves a proxy module
from the loader for that URL. `importOriginal()` inside a factory loads the
real source through a `?jsrex_original=1` identity, so partial mocks work
without mocking the original module's own import. Because ESM bindings are
immutable, a mock is bound at module evaluation: object mutation is visible,
reassigning the mocked binding is not.

A test file executes on its own runtime — the CLI gives each file its own
process — so module caches, mocks, globals and snapshot counters never cross a
file boundary. Files run in parallel by default; `jsrex test --serial` is the
only one-at-a-time mode. Path arguments may be files, directories or quoted
shell-style globs (`jsrex test 'js/test/**/*.smoke.js'`). A file may own a real
listener: while the harness runs, the engine drives the reactor, so `serve` plus
`fetch` works inside a test without any manual pumping.

A test declares its resource weight by chaining on the registration result —
`describe('…', () => {…}).size('m')` covers a whole suite, `test('…', fn).size('xl')`
sizes one test — defaulting to `xxs`. The parent scheduler reads the literal
call from the file's source before spawning it, then claims `2^n` of the
`--jobs` slots, so an `xl` file runs alone while eight `xxs` files share the same
capacity; `jsrex test --below=SIZE` skips the tests heavier than `SIZE`. The size
is also a time budget (2 s for `xxs`…`s`, 5 s for `m`, 10 s for `l`, 30 s for
`xl`): a test over it is reported in a `Slow tests` block, and a test that never
settles is killed and labelled `(timed out)` — including `beforeAll`, which would
otherwise hang the worker forever. `--reporter=dot|verbose` selects the progress
style; failures, slow call-outs and totals are printed after the run either way.

A suite that needs environment variables declares them in a `jsrex.test.json`
next to its tests (`{ "env": { "AUTH_MEMORY": "1" } }`). The nearest file above
the test, up to the directory the command ran in, is applied to that file's
worker process, so a suite can build an in-memory app without a shell wrapper or
a shared external service.

`assert` is a Node-assert-compatible facade over `expect`, kept for the
migrated smoke suites (`equal`, `deepEqual`, `ok`, `match`, `throws`,
`rejects`, …); new tests should use `expect` directly.

Bare specifiers resolve only through an import map: `<root>/importmap.json` for
a runtime, or the bundle's own `importmap.json` for a deployed worker. Map
targets are anchored to the map's directory when it is parsed, so the importing
module's location does not change the result. Only `imports` is in the frozen v0
schema; other keys are a load error, never ignored. The runtime does not read
`package.json`, resolve version ranges, or contact a registry.

`rt:signals` is a thin re-export of the vendored `@preact/signals-core`
(see §5). We do not fork its semantics; we add the batch-per-drain scheduler
around it.

`rt:process` gives child processes the `Deno.Command` experience — `Command`
(`args`/`cwd`/`env`/`clearEnv`/stdio modes + `{ encoding }`/`bufSize`),
`output()`/`status()`/`spawn()`, a `ChildProcess` (`pid`/`stdin`/`stdout`/
`stderr`/`status`/`kill`), async-iterable `Readable` with `bytes()`/`text()`/
`lines()`/`pipeTo()`, a backpressured `Writable`, and the `sh` tagged template.
`rt:desktop` reaches the Linux desktop: `readText`/`writeText` (clipboard),
`open(target)` (a file or URL, via the XDG `OpenURI` portal with an `xdg-open`
fallback) and `notify({ title, body })`, over a pure-Rust D-Bus client (no
`libdbus`). A missing display or session bus is a clean error value, never a
panic.
`rt:secrets` is the encrypted secret store: `createSecrets({ provider? })`
returns `info`/`list`/`get`/`set`/`remove`/`migrate`. The store is one
`secrets.json` per `$JSREX_STATE_DIR`; values are AES-256-GCM
(`v1/<base64(iv‖ciphertext)>`) under a master key wrapped by `systemd-creds`
(`systemd/user`, `systemd/system`), the desktop keyring (`secret-tool`), or a
0600 file (`file`). `plaintext` is accepted only when requested explicitly.
Provider selection is `secrets.json.scope`, then an explicit `provider`, then
first-available detection; a selected provider that fails is an error, never a
silent downgrade. No secret value is ever read from the environment.
`rt:cells` is the durable-object surface (S0): `cells.open({ class, id,
memory?, fenced? })` returns a `Cell` whose `cv` is a signal; `get`/`put`/`delete`/
`scan` take bytes or UTF-8 strings; `commit()` appends one log record, bumps
`cv` and yields one delta; `watch(prefix)` is an async iterable delivering one
delta per commit; `snapshot()` writes atomically; `evict()` parks and the next
`open` wakes. A dir-backed cell holds an exclusive `flock` on
`cells/<class>/<id>/LOCK` for the lifetime of its handles (released by `evict`
or when the last handle drops), so a second process gets `ErrorKind::WouldBlock`
with a message naming the holding pid; a `memory: true` cell has no directory and no
cross-process lock, and NFS is unsupported. Durable per-cell leases with an
epoch floor are part of S0 (`lease`/`renew`/`release`/`owner`, fenced
`put_if`/`delete_if`); a fenced cell (`fenced: true`, default `false`) requires
the live lease on every commit, as `commit({ owner, epoch })` or `commit()`
after `lease()` on the handle, where missing credentials are `InvalidInput` and
a stale, expired or foreign lease is `PermissionDenied`. An unfenced cell
commits as before; replication primitives are `export(fromSeq)`/`apply(segment)`, HTTP
`httpReplicator`/`replicaHandler` with retry/backoff, snapshot transfer for a
late joiner, and `commit({ peer })` waiting for a peer ack. Administration is
`cells.destroy(class, id)` (refuses live handles with `WouldBlock`/`live
handles` and a held `flock` with `WouldBlock`/`locked`; atomically renames the
cell to `cells/.trash/<token>/cell` with a hex `meta` sidecar, `NotFound` when
the cell is absent), `cells.restore(token)` (`NotFound` for an unknown or
malformed entry, `AlreadyExists` when the target has reappeared),
`cells.trash()` (newest first, `{ token, class, id, at, size }`, malformed
entries skipped), and `cell.history(from = 0, limit = 100)` reading the
persisted log as `{ commits: [{ seq, cv, ops }], floor, seq }`, where each op is
`{ key, size }` or `{ key, deleted: true }`, `from` is exclusive and `limit` is
clamped to `1..=1000`. Automatic peer discovery/consensus, a QUIC transport
and hibernating sockets are not — see `docs/data/durable-objects.md`.
`rt:apps` is the deployable-app table (ADR-0008). `openApps({ root, cell?,
memory?, name?, lease?, gc?, orphanTtl? })` returns `{ handler, push(record),
remove(host), list(), load(), close(), versions, rollback, gc, objects }`;
`push({ host, version, dir, entry })` starts the bundle in a **Worker** (its own
isolate) and hot-swaps an existing host route, and the route table is persisted
in the cell `class: 'apps', id: 'routes'`. With a lease, route writes are fenced
by `{ owner, epoch }`; expired object bodies and orphan blobs are reclaimed,
and `createPlacement()` selects a node deterministically. `handler` is a
normal `(Request) -> Response` function for `serve`/`router`; it forwards to the
worker over the ADR-0007 state plane. The app contract is a module exporting
`fetch(Request) -> Response` (or a default export with `fetch`); a bundle with
neither is served as static files from its own directory.
`rt:deploy` is the push side (ADR-0008): `deploy({ root, keys | token |
validate, apps, issuer?, audience?, leeway?, maxTtl?, maxBytes?, maxFiles?,
lease?, placement?, certs?, locks?, replay?, rateLimit?, onDeploy? })`
returns a path-agnostic handler — `POST` a `JSRX1` bundle, `GET` the app list,
`DELETE ?host=` to unmount. Auth is an Ed25519 (EdDSA) JWT from `keys` (public
JWKs) with a mandatory `exp` and a `scope` of `*`, an exact host, or a
`*.suffix` wildcard; the bundle's host must be in scope, list output is filtered
to it, and `DELETE` outside it is 403. `verifyToken`/`signDeployToken`/
`generateDeployKey` expose the same flow, and `kid` selects a key during
rotation. A legacy static `token` (constant-time compared) and a
`validate(token)` callback for an external IdP remain supported. `packBundle`
and `parseBundle` expose the wire format, which is a JSON header (`host`,
`entry`, SHA-256 `version`, ordered file list) followed by the file bytes; the
receiver verifies the digest. `jsrex deploy <dir> --to <URL> --host <HOST> --token-file <FILE>` is the client
(`--token`/`--token-env` also work; `--list` and `--remove <HOST>` manage
without a bundle, and `jsrex deploy keygen`/`token` mint keys and tokens).
`rt:net` adds `router()` (host/`*.suffix`/`*`, exact and trailing-`*` paths,
`:param` segments, `mount`, verb helpers, `remove`, `fallback`) and
`router.proxy(hostOrPattern, target, { stripPrefix })` (the upstream body is
relayed as a stream; hop-by-hop headers are stripped). `deployServe({ ...serveOptions, root, keys, lease?, placement?,
certs? })` composes the listener, deploy endpoint and app fallback, and binds a
per-host SNI identity through an opt-in cert store (`createCertStore`,
`op_http_set_identities`). Placement nodes may carry a `url`; a push/remove for
another node is forwarded to `${url}${path}` with `x-jsrex-forwarded: 1`, with
health-aware, bounded failover across the configured URLs (a second forward
that would loop is refused), while a node without a `url` still gets
`409`/`x-placement-node`. Deploy guard state can be shared and made atomic with
`createCellGuardStore()` and its per-key `lock`. Deploy never binds a listener by itself, never
reloads a module outside the worker, and never issues or renews certificates:
provisioning stays external and TLS identities remain explicit.
`rt:gateway` composes a deploy node in one call: `startGateway({ host,
httpsPort, httpPort?, appsRoot, keys, tls, acmeRoot?, http?, sites?, cloud?,
control?, fallback?, routes?, onDeploy?, afterStart? })` binds `deployServe`,
HTTP/3 over the same `node.handler`, and a plain-HTTP front (ACME webroot,
optional `tailscale-control-protocol` splice, redirect honouring `http.redirect`,
default 308). `tls: { dir, defaultHost?, certPath?, keyPath?, reload?,
reloadSignal? }` is a `createCertStore` over `<dir>/<stem>.pem` + `<stem>.key`;
`refreshIdentities()` re-syncs the store and hands the identities to the QUIC
listener. `sites` are static roots with HSTS/nosniff headers, `control` is the
headscale site (`/`, `/web`, reverse proxy, ts2021 tunnel), `/_health` and
`/_cloud` are scoped by `cloud.host`, and `fallback` is `'not-found'` or a
`{ host, keepOriginalHost? }` forward into the app table.
`rt:dns` is the authoritative-DNS surface: `createControl({ bin?, server?,
tokenFile?, timeout?, env? })` spawns the `dnsrex` sidecar and exposes
`status`/`zone`/`publish`/`check`; `createProvider(control)` is the DNS-01
present/cleanup pair; `dnsMismatches(domains)` checks A/AAAA; `loadReplicas` +
`replicaStatus`/`replicaZone` read the replica registry; `startReplication()`
pumps committed segments to the replicas.
`rt:web` provides the Web-API globals (`crypto` incl. `subtle` — SHA digests,
HMAC, AES-GCM/CBC/CTR/KW, HKDF, PBKDF2, ECDSA, Ed25519, X25519, RSA (incl. OAEP
and keygen); `atob`/`btoa`, `structuredClone`, `performance`, `DOMException`,
`URL`/`URLSearchParams`, `URLPattern`, `URL.canParse`/`URL.parse`, `Blob`/`File`,
`FormData`, `EventSource`, `EventTarget`/`Event`/`CustomEvent`,
`URL.createObjectURL`/`URL.revokeObjectURL`, `FileReader`, `navigator`
(`hardwareConcurrency`/`userAgent`/`language`/`languages`/`platform`/`onLine`),
`PerformanceObserver`/`PerformanceEntry`,
`AbortController`/`AbortSignal`, `MessageChannel`/`MessagePort`/`BroadcastChannel`
(cross-worker over a named process-wide bus), `localStorage`/
`sessionStorage`, `CompressionStream`/`DecompressionStream`
(gzip/deflate/deflate-raw), `createImageBitmap`/`ImageBitmap` (PNG + JPEG), and
streams (`ReadableStream`/`WritableStream`/`TransformStream`, incl. `tee()`,
`ReadableStream.from()` and BYOB readers), plus a headless DOM subset (`document`, `Element`/`HTMLElement`, `textContent`/
`innerHTML`, `querySelector`, `EventTarget`-based events)). The
backend is `ring` where it can be and small RustCrypto crates where it cannot.
Still no `EventEmitter` anywhere.

`navigator.gpu` (desktop profile) is a compute-only WebGPU subset: adapter/
device, buffers, WGSL compute pipelines, bind groups, command encoder, queue
submit and mapped readback. There is no canvas/swapchain; `getMappedRange`
returns an explicit copy. `AudioContext`/`OfflineAudioContext` (desktop profile)
provide the Web Audio graph subset — buffers, buffer sources, oscillators, gain,
AudioParam scheduling and a PipeWire/Pulse output via `cpal`; no AudioWorklet or
media decoding. `rt:stun` and `rt:turn` (headless) expose async STUN binding and
UDP TURN allocation — client and server — over `rt-net` UDP; TCP/TLS TURN relay
is out of scope. WebRTC (DTLS/SCTP/SRTP) is **not shipped**: the available
sans-I/O crate pulls an aws-lc C build, which the dependency rules reject.

### HTTPS + SNI + hot reload (Track K)

`serve({ port, tls }, handler)` is HTTPS-aware (`rt-http`). `tls` is one of:

```js
{ cert, key } | { certPath, keyPath }               // single/default identity
[{ names: ["a.example"], cert, key }, …]             // SNI array (entries w/o
                                                    //   `names` are the default)
{ identities: [{ names, cert, key | certPath, keyPath }, …], default?, reload? }
```

An identity's PEM is inline (`cert`/`key`) or **file-backed**
(`certPath`/`keyPath`). Certificates are chosen by the client's **SNI** name with
RFC 6125 semantics: exact names beat wildcards; a wildcard `*.example.com` matches
exactly one label (`a.example.com`, not `a.b.example.com` or the apex); matching is
case-insensitive; an unmatched or absent SNI name presents the **default**
identity. The resolver is a custom `ResolvesServerCert` over live state
(`RwLock<Arc<CertSet>>`), so certificates can be **reloaded hot**:
`server.reload()` (op `op_http_reload`) re-reads file-backed identities and swaps
them in atomically — no rebind, existing connections untouched, the next
handshake sees the new set; a bad PEM keeps the old set and returns the error.
`server.setIdentities(identities)` (op `op_http_set_identities`) installs a
brand-new SNI set at runtime, so `createCertStore({ dir })` can bind a host
during deploy; the no-SNI default remains fixed at bind time. Client-certificate
authentication is listener-level: `tls.clientAuth` is
`{ ca | caPath, required?: boolean }` and builds a rustls `WebPkiClientVerifier`
(`required` rejects anonymous clients; `optional` accepts them but still
rejects an untrusted certificate). Identity reload does not drop it.
`{ reload: true }` additionally auto-watches the cert/key files (via `rt-io`'s
`fileSignal` on the tick). The client (`fetch`) derives its SNI / cert name from
the URL host (never the dialed IP); `fetch(url, { address, serverName })` may
override the dial target and the name independently. HTTP/2 `fetch` reuses a
pooled persistent connection for sequential requests (one in-flight stream per
connection; concurrency uses multiple sessions); HTTP/1.1 is unchanged.

`Response` accepts a `ReadableStream` body: the server sends it as HTTP/1.1
chunked or HTTP/2 DATA, pulling at most one bounded chunk per tick and honoring
HTTP/2 flow control (and HTTP/1.1 writability). Stream ids are single-use and
cancel with the connection. Request bodies stream on `rt:http`: `request.body`
is a `ReadableStream` for HTTP/1.1 chunked/content-length and HTTP/2 DATA,
acknowledged only as JS pulls (256 KiB h1 buffer, h2 flow-control window);
`bytes()` still collects a body that was not streamed. The plaintext `rt:net`
server uses the same streaming request path (HTTP/1.1 chunked/content-length).

`serve({ port, threads: N })` (Track D) is the explicit opt-in for N
shared-nothing worker runtimes: the module is re-run in N `Worker`s (`rt-workers`),
each running the handler in its own isolate, while a native acceptor pool fans
accepts. With no `threads` (the default) there is one handler runtime with shared
state, and the acceptor pool is a pure optimization that hands every socket to
it. Socket handoff — `server.passConnection(connId, channel)` to a `Worker`
running `serve({ adopt })` — is the custom-topology primitive; accept threads are
not handler threads. WebSocket
(RFC 6455) is first-class (Track D): `serve` upgrades via a `Response` marker and
the client `WebSocket` is exported from `rt:net`/`rt:std`; messages surface as
signals or `await ws.recv()` / `for await (const f of ws.frames())` — never an
`EventEmitter`. `ws://` and `wss://` (TLS upgrade included) support
`permessage-deflate`; control frames are never compressed.

Connection handoff is the routing primitive (ADR-0007). It has two planes and
the API names which one it uses:

- **Descriptor plane** (`SCM_RIGHTS`): accepted plaintext TCP before user-space
  state exists (`server.passConnection(connId, channel)` → `serve({ adopt })`),
  and UDP (`socket.pass(channel)` → `await udp.adopt(channel)`).
- **State plane** (in-process typed queues): TLS/HTTPS connections, including
  upgraded `wss`. `server.passConnection(connId, channel)` on the HTTPS handle →
  `serve({ adoptTls: channel }, handler)`, which binds no listener;
  `server.adopted()` yields adopted `ServerWebSocket`s. The receiver allocates
  its own arena slots and re-arms `Recv`; `rustls`/frame-assembler state moves
  as-is. Handoff is refused (never silently corrupt) when output is in flight,
  ciphertext/plaintext is buffered, `wants_write` is true, an SSE subscription
  exists, or HTTP/2 stream state is live.
- Already-parsed requests are not a zero-copy unit: `await request.forward(channel)`
  copies metadata/body explicitly and relays the `Response`;
  `for await (const call of adoptRequests(channel)) call.respond(res)`. The
  zero-copy path is always the connection, before parsing.

The server advertises ALPN `["h2", "http/1.1"]` and prefers `h2`: an HTTP/2
client is served by the **in-house** framing layer
(`crates/rt-http/src/http2`, HPACK via `httlib-hpack`) over the same TLS
transport and the **same** `serve()` handler / `dispatch`/`respond` path as
HTTP/1.1, while everyone else gets HTTP/1.1. The framing layer is the only
HTTP/2 implementation in the tree — both `serve` and `fetch` drive it, over TLS
(`h2`) and cleartext prior-knowledge h2c, which shares the listener; the `h2`
crate is gone (ADR-0005).

## 4. Batch-per-drain protocol

Native sources never call into JS one event at a time.

1. Ring completions are written into a **per-thread update buffer** as
   `(cell_id, version)` pairs. No JS runs.
2. Once per loop tick, JS calls **`op_sig_drain`**, which drains the whole
   buffer and returns it.
3. JS applies the drained updates inside a single **`batch()`**, which
   triggers exactly one effect flush.

Invariant: **one CQ drain ⇒ one effect flush.** No thundering herds, no
glitchy intermediate states. This is what makes signals core to the runtime
rather than a library bolted on.

While the loop is running, the tick is **the only drainer**. Ops read outside
the routing tables (`fetch`, file I/O, response bodies) **watch** their op id;
the tick parks a watched completion and wakes the watcher instead of handing it
to a routing table. Multishot ops stay watched across re-arms. There is no
polling interval and no second scheduler: progress is readiness (or a parked
completion), never a clock. A script with no loop may drive the queue itself;
it **defers** every completion it does not own to the next tick, so nothing is
ever dropped. No awaiter may swallow another source's completion.

### Native cells

A cell is a fixed slot holding a value and a monotonic version counter.

- Cheap values (numbers, booleans, counters) are read straight from memory via
  `op_sig_cell_read` with no further op.
- Richer values are fetched once, when their version moves. Cells stay cheap;
  rich payloads cross the boundary lazily, on change only.

### OS signals

`op_os_on_signal` owns its signal **process-wide**, never per thread. One
`sigaction` handler is installed per watched signal; it only bumps an atomic
count and writes an `eventfd`, and the watch parks an `eventfd` read on the
ring. A process-directed signal (`kill_pid(…, PIDTYPE_TGID)` — the VT
release/acquire handshake) therefore reaches the loop whichever thread the
kernel picks, even when workers do not block it. The published value is that
absolute count, so no delivery is lost between ticks.

The trace toggles register with the same handler instead of installing their
own disposition: a signal that is both watched and used for tracing runs both,
and neither silently replaces the other.

## 5. Pins

Exact versions, frozen. Bump deliberately and record it here.

| Crate / package | Pin | Notes |
|---|---|---|
| `deno_core` | `0.414.0` | vendored; embedding kept thin so we can drop to raw `v8` |
| `v8` | `158.1.0` | transitive via `deno_v8 0.6.0`; **not** pinned directly |
| `io-uring` | `0.7.17` | low-level ring |
| `tokio` | `1.54.2` | `AsyncFd` readiness + timer around the ring fd |
| `libc` | `0.2.191` | errno + `openat`/`statx`/`sockaddr`/`inotify` constants |
| `redb` | `5.0.1` | embedded KV substrate for durable cells (`rt-cells`); pure Rust, `libc` only on Linux, one `cell.redb` per cell; the 5.0 encoding change touches only `Option` values, so existing tables open unchanged |
| `rusqlite` | `0.44.0` | SQL-cell substrate (`rt-cells`, cargo feature `sqlite`, off by default); `bundled` + `session` (enables `SQLITE_ENABLE_SESSION` and `SQLITE_ENABLE_PREUPDATE_HOOK`) |
| `libsqlite3-sys` | `0.41.0` | vendored SQLite **3.55.0** via `bundled`; never links a system SQLite |
| `arboard` | `3.7.0` | `rt:desktop` clipboard text (`rt-os`); `default-features = false` drops the `image` bundle, leaving a shallow pure-Rust tree (`x11rb`, `parking_lot`, `percent-encoding`, `log`). The XDG-portal / `org.freedesktop.Notifications` D-Bus calls use `rt-os`'s own minimal client (`desktop/dbus`) over a Unix socket — no D-Bus crate is pinned |
| `httparse` | `1.10.1` | zero-copy HTTP/1.1 parsing (`rt-net`) |
| `rustls` | `0.23.49` | TLS (`rt-http`, `rt-quic`); `default-features = false`, `aws_lc_rs` and `ring` enabled (HTTP uses `aws_lc_rs`, QUIC `ring`) |
| `rustls-pemfile` | `2.2.0` | PEM cert/key loading (`rt-http`) |
| `webpki-roots` | `1.0.12` | Mozilla root CAs for the `fetch` client (`rt-http`) and the HTTP/3 client's default trust store (`rt-quic`) |
| `rcgen` | `0.14.12` | self-signed test certs (`rt-http`) and the local dev CA/leaf + ACME CSRs behind `jsrex serve` (`rt-core::dev`); `ring` backend |
| `httlib-hpack` | `0.1.3` | HPACK decode/encode for the in-house HTTP/2 framing, server **and** client (`rt-http`, ADR-0005); 2-crate tree |
| `httlib-huffman` | `0.3.4` | HPACK Huffman string codec (`rt-http`, ADR-0005) |
| `quinn-proto` | `0.11.19` | QUIC state machine over the ring (`rt-quic`); no tokio, no `quinn`/`quinn-udp` socket (ADR-0004); `rustls-ring`, no `aws-lc-rs` |
| `h3` | `0.0.8` | HTTP/3 framing + QPACK (`rt-quic`); **vendored** at `vendor/h3` (MIT, upstream `43745ad8`) to wire the dynamic QPACK table; `tokio` is `sync`-channels only, no I/O backend (ADR-0004). See `vendor/h3/README.md` |
| `tokio-rustls` | `0.26.6` | dev-only: external TLS for the ALPN-negotiation probes and the HTTP/1.1 engine test client (`rt-http`, `rt-core`); tests use the `aws_lc_rs` provider |
| `libloading` | `0.9.1` | `dlopen` foundation (`rt-ffi`, `rt-plugin`) |
| `sha1` | `0.11.0` | WebSocket handshake accept-key (`rt-net`); SHA-1 for the RSA family (`rt-core`, engine) |
| `base64` | `0.23.1` | WebSocket handshake accept-key (`rt-net`); secret-store payloads (`rt-secrets`) |
| `getrandom` | `0.4.4` | STUN/TURN nonces (`rt-stun`); master-key and IV generation (`rt-secrets`) |
| `serde` / `serde_json` | `1.0.230` / `1.0.157` | import maps (`rt-core`); secret-store JSON (`rt-secrets`) |
| `ring` | `0.17.14` | SHA digests, HMAC, HKDF, PBKDF2, ECDSA P-256/P-384, Ed25519 (`rt-core`, engine feature) |
| `sha2` | `0.11.3` | SHA-2 primitives for the WebCrypto completions (`rt-core`, engine) |
| `aes` | `0.9.4` | AES-CBC/CTR/KW (`rt-core`, engine) |
| `aes-gcm` | `0.11.1` | AES-GCM, all key sizes incl. 192-bit (`rt-core`, engine); secret-store values (`rt-secrets`) |
| `rsa` | `0.10.0` | RSA (RSASSA-PKCS1-v1_5, RSA-PSS, RSA-OAEP), key generation, all WebCrypto hashes (`rt-core`, engine) |
| `p256` / `p384` / `p521` | `0.14.0` / `0.14.0` / `0.14.1` | ECDH (and ECDSA for P-521) (`rt-core`, engine) |
| `x25519-dalek` | `3.0.0` | X25519 agreement (`rt-core`, engine) |
| `flate2` | `1.1.11` | `CompressionStream`/`DecompressionStream` (gzip/deflate/deflate-raw); pure-Rust `miniz_oxide` backend only, no C `zlib` (`rt-core`, engine) |
| `html5ever` | `0.40.1` | browser-grade HTML tree construction for `innerHTML`/`DOMParser` (`rt-core`, engine); pure Rust, no C build, `default-features = false` |
| `wgpu` | `31.0.1` | compute-only WebGPU (`rt-gpu`, feature `gpu`/`desktop`); `vulkan` + `gles` + `wgsl`, no dx12/metal/webgpu. 69-crate tree |
| `cpal` | `0.18.2` | Web Audio output (`rt-audio`, feature `audio`/`desktop`); PipeWire host (`pipewire 0.10.1`), ALSA fallback. 60-crate tree |
| `hmac` | `0.13.0` | STUN/TURN MESSAGE-INTEGRITY (`rt-stun`, feature `stun`/`headless`) |
| `md-5` | `0.11.0` | TURN long-term credential key (`rt-stun`) |
| `crc32fast` | `1.5.6` | STUN FINGERPRINT and cell log/snapshot CRC (`rt-stun`, `rt-cells`) |
| `png` | `0.18.1` | PNG decode for `createImageBitmap` (`rt-core`, engine); pure Rust |
| `jpeg-decoder` | `0.3.2` | JPEG decode for `createImageBitmap` (`rt-core`, engine); `default-features = false` drops `rayon` |
| `oxc_allocator` … `oxc_transformer` | `0.163.0` | JSX transform in the loader (ADR-0003); lockstep, optional behind `engine` |
| `@preact/signals-core` | `1.15.0` | vendored under `vendor/signals-core`, MIT |
| `preact` | `11.3.0` | vendored under `vendor/preact`, MIT |
| `htm` | `3.1.1` | vendored under `vendor/htm`, Apache-2.0 |
| `preact-render-to-string` | `6.8.4` | vendored under `vendor/preact-render-to-string`, MIT |
| `gtk` | `0.19.0` | optional, behind `rt-ui`'s `webview` feature (off by default) |
| `webkit2gtk` | `3.1.0` | optional, behind `rt-ui`'s `webview` feature (off by default) |
| `javascriptcore-rs` | `2.1.0` | optional, behind `rt-ui`'s `webview` feature (off by default) |
| `gpui` / `gpui_platform` | `0.3.0` / `0.3.0` | optional native window stack (`rt:gpui` module) |

Rust toolchain: pinned in `rust-toolchain.toml` at **`nightly-2026-10-15`**
(`rustc 1.101.0-nightly (7df81381d)`) because `v8` requires a nightly.

Kernel baseline: **6.x LTS or newer**, chosen from the opcodes actually used
(multishot `accept` + provided buffer rings). Below it, fail with a clear
message, not a cryptic `EINVAL`. The dev machine here reports `7.2.8`.

## 6. Non-goals (v0)

- Node.js / npm compatibility, CommonJS, `package.json` semantics
- TypeScript in any form (no transpiler, no type stripping). JSX is in scope and is *not* TypeScript: the loader transforms it (ADR-0003).
- Backwards compatibility — including with ourselves before 1.0
- Windows and macOS
- Passing test262, WPT or any third-party conformance suite. We keep our own
  smoke tests and say loudly in the docs where we deviate.
- A permissions, sandbox or resource-quota model. This is a runtime for trusted
  code; quota and isolation policy belong to the host/container.
- A package manager, or any build/bundling step. jsrex runs modules as written;
  compiling and bundling belong to a separate app.
- DOM layout/CSSOM, GPU canvas/swapchain, AudioWorklet and
  `decodeAudioData`. The DOM and desktop surfaces are a headless subset in v0.
- Wayland-native desktop paths. **X11 is the desktop API** (the clipboard is
  `arboard` over X11); XWayland covers Wayland sessions. Wayland protocol work
  is explicitly not tracked.
- WebRTC media/DTLS/SCTP. STUN and UDP TURN are in `rt-stun`; a full
  `RTCPeerConnection` needs a DTLS/SRTP stack without a C/OpenSSL build, which is
  not available in the accepted dependency set. No fake peer connection is
  shipped.

## 7. Zero-copy result path (ADR-0002)

The kernel-to-JS data path is zero-copy by construction. This is a hard
requirement, not an optimization.

- **Arenas.** The runtime owns page-aligned arenas registered with the kernel
  (io_uring buffer rings, fixed buffers). Each arena is exposed to V8 exactly
  once as an external-backed `ArrayBuffer`.
- **Results are references.** Native ops never return payload bytes. They return
  `BufRef { arena, offset, len }`; JS materializes a `Uint8Array` view over the
  arena `ArrayBuffer` — no copy.
- **Lifetime.** A view is valid until released or, at worst, the end of the next
  tick. A buffer is re-armed only when its refcount reaches zero. Retaining a
  view past that requires an explicit `retain(view)`, which copies — the only
  permitted copy, and never on a hot path.
- **TX.** Writes/sends carry a `BufRef` into an arena; the kernel reads in place.
  Response bodies follow this: JS-origin bytes are staged in the tx arena (the
  permitted copy), but a `new Response(file(path))` body is `mmap`'d and sent
  from the mapping, and a `new Response(Uint8Array|ArrayBuffer|SharedArrayBuffer)`
  body is registered as an **external arena** (its backing memory) and sent in
  place — no copy into user space. See `net.js` `file()` and
  `op_net_body_register`. HTTP/3 responses take the same `{ arena, offset, len }`
  reference: an arena-backed `Uint8Array` returned by a handler (a `readFile`
  result, a forwarded `quicFetch` body, a registered chunk) is leased and the h3
  send reads it in place, so no payload `Vec` is materialized.
- **Bus.** Messages ride one POSIX shared-memory segment (`rt-bus`), not an op
  payload: a publisher copies bytes in once, and every subscriber — in any
  runtime or any process on the host — reads a `Uint8Array` view over the same
  block. A frame lives until the next drain or an explicit release, the same
  lifetime rule as an arena slot.
- **Files.** `readFile` is `openat` + an io_uring read into an arena slot,
  returned as an arena-backed `ArrayBuffer` (no `mmap`).

**Invariant: zero memcpys between the kernel and a JS-observable view on the
recv/read hot paths.** Benchmark assertions must count copies, not just bytes.
