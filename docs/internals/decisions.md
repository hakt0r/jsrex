# jsrex decision log (ADRs)

Short, dated records of decisions that are expensive to reverse. Newest first.

## ADR-0019 — QuickJS is a second backend of the same engine, not a fork

Status: accepted · 2026-10-31 · docs: [`size.md`](../benchmarks/size.md),
[`getting-started.md`](../getting-started.md), contracts §5

**Context.** The release binary is 67.7 MiB stripped and 31.7 MiB of it is V8 +
ICU. `deno_core =0.412.0` already depends on the `deno_v8` facade, and that
facade compiles either `rusty_v8` or `v8x` — a reimplementation of the `v8__*` C
ABI over QuickJS-ng. Deno ships the same switch as `--engine quickjs`.

**Decision.** jsrex exposes it as a feature, not a fork. `engine`/`headless`
stay V8 and remain the default; `engine-quickjs`/`headless-quickjs` swap the
backend underneath the same ops, the same loader and the same JS, and `rt-cli`
builds the second artifact with `--no-default-features --features quickjs`. The
backends are mutually exclusive because `deno_v8` `compile_error!`s when both
are on, so `engine-core` is the backend-free marker the source gates on and the
backend features are never combined.

Nothing above the engine changed: no `op2` body, op name or JS module. The two
zero-copy sites already pass a no-op deleter, which is the one case where
`v8x` aliases the external pointer instead of copying it, so ADR-0002 still
holds.

**Evidence.** 537/537 JS smoke tests and all `rt-workers` tests pass on the
QuickJS artifact; `rt-core` is 166/167 on both backends, the one failure being
the sandbox's TURN round-trip. Stripped size is 27.0 MiB against 67.7 MiB
(−60.2%), of which the engine is 1.4 MiB instead of 31.7 MiB.

**Rejected.** Porting the 91 `v8::` call sites to `rquickjs` would take weeks and
fork the op surface away from `deno_core`; a separate binary crate would
duplicate the runtime; staying V8-only leaves half the binary in the engine.

**Consequences.** No JIT: the hot path is Rust, so the smoke suite still runs in
~0.6 s, but CPU-bound JS is slower. QuickJS does not receive V8's security
updates, so the QuickJS artifact is not for untrusted input — Deno's caveat,
unchanged. `Intl` survives because `v8x` implements it on icu4x, which drops the
`icu` group from 11.82 MiB to 0.09 MiB; that, not icu4x in front of V8, is where
the headroom is, because V8's `icudt77_dat` blob is compiled into its static library
and only a from-source V8 with i18n disabled removes it (and with it `Intl`).
`engine.v8Flags` remains a V8-only escape hatch.

## ADR-0018 — The message bus is one shared segment, not a socket

Status: accepted · 2026-10-29 · docs: [`bus.md`](../api/bus.md), contracts
§§2/4/7

**Context.** Runtimes already had two ways to share data: `BroadcastChannel`,
which copies a message into every receiver, and `sharedSignal`, which mirrors a
value per tick and copies the bytes on every fetch. Neither could carry one
payload to many readers without paying once per reader, and neither crossed a
process boundary at all. The obvious move — a socket protocol with a broker —
stacks a copy per hop on top of the copy the kernel already makes.

**Decision.** `rt-bus` is one POSIX shared-memory segment per bus name, mapped
read-write by every process of the same user on the host. A publish copies the
payload **once** into a size-class block (256 B … 1 MiB, one free list per
class); each subscriber receives an `(offset, len)` frame and builds a
`Uint8Array` view over the mapping it already holds. Members, topics, inbox
rings and refcounts live in the segment, so no pointer crosses a process and no
part of the delivery path allocates.

Delivery stays on the tick: the inbox is drained once per tick inside the same
`batch()` as every other native source (§4). A member with topics is a
readiness source — it is never idle, and the wait returns as soon as its inbox
has an arrival, sliced at the 1 ms the reactor already parks in. No timer, no
second scheduler, no fd to pass.

Crashes are part of the contract, not an edge case: the segment lock is a
process-shared **robust** mutex, so a death mid-operation yields `EOWNERDEAD`
to the next locker, which rebuilds every free list from reachability in the
live members' rings; members record their pid and a dead one is reaped on the
next join.

**Rejected.** A Unix socket with `SCM_RIGHTS` and a broker is the ZMQ shape, but
it copies on every hop and needs a rendezvous daemon; we keep the name-based
rendezvous (POSIX shm) and drop both. `io_uring` futex ops would remove the 1 ms
slice, but they are a kernel-version floor and a second completion source for a
gain the reactor's own slice already hides. A general-purpose shared allocator
was rejected for size classes: they need no coalescing and can be rebuilt from
scratch after a crash.

**Consequences.** Payloads are bytes; a caller that wants a JS object serialises
it into the frame itself. The bus is not a handoff channel: a one-shot message
whose consumer owns the bytes afterwards (forwarded request bodies,
`postMessage`) still copies, because the consumer's lifetime outlives the frame.
It is for fan-out and for values a cell retains. Host and user scoped: no
network transport, 64 members, 256 **concurrently live** topic names (a slot is
reclaimed as soon as no member subscribes and no queued frame names it), 48-byte
topic names, 1 MiB per frame. A long-lived process may cycle through any number
of names; only 256 at once is refused.

## ADR-0017 — The node inventory is the source of truth

Status: accepted · 2026-10-29 · docs: [`cli-config.md`](../deploy/cli-config.md),
[`node-setup.md`](../deploy/node-setup.md)

**Context.** Node facts were split across three places: `nodes.json` held
endpoints and credentials, the cloud graph held `addrs`/`rdns`/`url`, and a
homelab NAT forced `/etc/hosts` pins so a local client could reach a node whose
public address did not route inward. The pin made a broken probe path look
healthy and shadowed the address dyndns had published. Node identity was also
latent: only `url` and `tags` flowed between local and graph.

**Decision.** The local `nodes.json` record is the source of truth for node
identity. A record carries `url`, `ssh`, `remote_jsrex`, `signing_key`,
`deploy_root`, `cloud_root`, `aliases`, `tags`, `addrs`, `mesh`, `dynamic` and
`rdns`. Two commands move it:

- `jsrex node apply <name>` publishes the local record into the graph; the
  graph is the shared server-side mirror that other machines and
  `nodes.example.com` read.
- `jsrex node sync <name>` mirrors graph → local.

Neither direction drops a field the other side does not carry.

`mesh` is the probe path. `nodes.example.com` dials the `mesh` address and keeps the
public hostname as SNI and `Host`, so a node behind a NAT that drops inbound
traffic still reports `/_health` without a second public address.

`dynamic: true` marks an address owned by dyndns. Cloud DNS derivation skips the
node, so it cannot overwrite the record the updater publishes. `addrs` remains
the current public address for readers that need it.

**Consequences.** `/etc/hosts` pins are deleted, not documented as a workaround.
Local-only fields (`ssh`, `signing_key`, aliases, tokens) survive both
commands. The graph keeps its revision and pinning rules; `apply` writes only
the declarative fields of the named record. A node record can now be reviewed,
committed and reproduced without reading the machine it describes.

## ADR-0016 — kTLS is installed adaptively; whole request bodies cross as arena views

Status: decided · 2026-10-26 · measurement: [`bench-tls.md`](../benchmarks/bench-tls.md)

**Context.** The TLS record layer dominated CPU on the server, and request
bodies crossed into V8 as a fresh `ArrayBuffer` per request. The latter was the
dominant upload cost: V8 accounting a 64 KiB–1 MiB backing store per request
triggered a mark-compact roughly every 25 ms (220 in a 4 s trace).

**Decision.** Two rules, both measured against the alternatives:

1. **kTLS is adaptive, not eager.** The handshake stays in rustls; a connection
   installs kernel record handling only after it sees a request body or response
   of 16–32 KiB, where per-record syscalls pay for themselves. Small records keep
   the cheaper userspace path. `config.json` `tls.ktls: "eager"` (or
   `ServeConfig::ktls(true)`) installs at handshake for static-file-only
   deployments; `tls.ktls: "off"` pins rustls. The install is two-phase: cancel
   the multishot recv, drain every pending record, and install only when rustls
   has no buffered plaintext, ciphertext, or writes left — that also flushes
   session tickets. Phase two is allowed to fail: if the cancelled read's
   terminal CQE leaves rustls holding a partial record that only more ciphertext
   can finish, the connection leaves the arming phase, re-arms its read and
   retries once the pump catches up. The switch never waits forever for bytes
   that no queued op can deliver.
2. **A whole request body is one native copy into a server arena**, then handed
   to JS as a `Uint8Array` over the cached arena `ArrayBuffer`.
   `op_http_request_take` transfers the same `Vec` to V8, so the body crosses the
   bridge once. A body larger than a 1 MiB slot keeps the owned-bytes path. A
   streamed head is copied once into a stable per-connection slot because a later
   read can reuse the arena slot it came from.

**Consequences.**

- `request.bytes()` is valid until the response is submitted; retaining it
   requires an explicit copy. This is the documented trade, not a bug.
- A view's `.buffer` is the whole body-arena chunk, so neighbouring slots are
   reachable through it. The clean fix is one cached `ArrayBuffer` per slot;
   not done.
- A record rustls rejected is never fed back to it: once a fatal error latches,
   the driver stops calling `process_new_packets` and flushes only the queued
   fatal alert. Re-processing the offending record would make rustls emit a
   second alert, which it asserts against.
- A phase-two switch that cannot install yet re-arms and retries; the pump, not
   a timer, is what makes the retry possible. A connection is never left deaf
   with no read armed (the old `code=000` failure).
- Body-arena geometry is fixed (1 MiB × 16 per chunk, up to four chunks,
   allocated lazily) and is not yet a `ServeConfig` knob.
- Server drop returns the arena to the reactor pool while JS views may alias
  it; the `op_core_arena` cache pointer check is the guard. Same class as the
  plaintext and transmit pools.

**Rejected (do not retry without new evidence).**

| Idea | Result |
| --- | --- |
| kTLS TX-only hybrid (kernel `send`, rustls receive) | Regression: rustls RX 134,876 @ 72 µs vs kernel RX 162,796 @ 59 µs on 64 KiB POST. |
| Eager kTLS as the default | −10 % on 12-byte requests, +8 % on 1 MiB GET; adaptive wins overall. |
| One-shot `RecvOne` as the only RX path | Correct but −4 % on 12-byte requests; hence adaptive. |
| Enlarging receive slots for kTLS | No change; kTLS delivers per record regardless. |
| A per-request V8-owned body buffer | The original upload regression; replaced by arena views. |
| Shrinking the file pump to one quantum per flush | p99 17.9 ms and 0.85× Bun on 1 MiB GET; loop to `EAGAIN` instead. |
| Fusing the drain into `op_core_wait` | Broke 18 engine tests; `__jsrexTick` owns the drain. |

The headline numbers and the method live in [`bench-tls.md`](../benchmarks/bench-tls.md);
the code is the contract for the exact geometry.

## ADR-0015 — SQL cells replicate per-commit SQLite session changesets; migrations ship as SQL text

Status: accepted · 2026-10-23 · design: [`durable-objects.md`](../data/durable-objects.md) §Replication

**Context.** A SQL cell is one SQLite database per cell, with the engine chosen
at creation; the `JSEXLOG` KV cell path is untouched and the two engines
coexist. Replication must be logical, not page/WAL shipping, and group commit is
one outer transaction per runtime tick with one `SAVEPOINT` per logical commit.
A spike on rusqlite 0.40.2 / libsqlite3-sys 0.38.2 / bundled SQLite 3.53.2
measured the session extension rather than assuming it. Findings:

1. The `session` feature exists and compiles: it enables
   `SQLITE_ENABLE_SESSION` and `SQLITE_ENABLE_PREUPDATE_HOOK`, and
   `rusqlite::session` provides a safe API (`Session`, `Changeset`,
   `ChangesetIter`, `ChangesetItem`, `ConflictType`, `ConflictAction`,
   `Connection::apply`). Capture, iteration and apply need no unsafe FFI.
2. A single session for the whole batch is **cumulative** —
   `sqlite3session_changeset()` does not reset — so per-commit deltas require
   **one `Session` per logical commit**, created inside its `SAVEPOINT` and
   dropped on rollback or release. Verified: two commits in one outer
   transaction produce two one-row changesets.
3. Generation materializes against current DB state. Commit A's changeset must
   be captured inside A's savepoint, never after commit B has touched the same
   row.
4. DDL (`CREATE`/`ALTER`/`DROP`) and `PRAGMA user_version` are **not** in
   changesets, so migrations cannot be replicated as changes.
5. Tables without a declared `PRIMARY KEY` are **silently skipped** by
   `sqlite3session_attach`.
6. `_jsrex_log` must be excluded from attachment; attaching it would leak log
   writes into the changeset.
7. Apply is conflict-checked by SQLite: duplicate insert →
   `SQLITE_CHANGESET_CONFLICT`, divergent row → `SQLITE_CHANGESET_DATA`,
   deleted row → `SQLITE_CHANGESET_NOTFOUND`.
8. The outer `COMMIT` is the only durability point. `synchronous=FULL` + WAL
   fsyncs once per outer `COMMIT`, not per savepoint, so a crash mid-batch
   leaves zero rows visible and a per-logical-commit `process` ack before the
   outer `COMMIT` is impossible.
9. Generated columns are omitted from changesets; virtual tables and FTS5
   shadow tables are not captured.
10. A preupdate hook on the same connection while a session exists is a
    documented incompatibility; do not register one.
11. Cost: `changeset()` queries the DB per touched PK and a session per commit
    adds a hook/allocation cycle, so touched rows per tick must be benchmarked
    before scaling.

**Decision.**

- Use logical **session changesets**, one `Session` per savepoint. Capture the
  changeset **inside** the savepoint, write it to `_jsrex_log` in that same
  savepoint, and `RELEASE`; a rollback then removes the data and the log row
  atomically.
- Migrations are **SQL text records (record kind 3)** carrying the resulting
  schema version. A replica applies that SQL; it never runs its own migration
  list.
- Require a non-NULL `PRIMARY KEY` on every replicated table, enforced by an
  authorizer/lint at migration time; attach only data tables and exclude
  `_jsrex_log` from attachment.
- Put `cv` in every `UPDATE`'s `SET` clause, so the old `cv` travels in the
  changeset and divergences surface as `SQLITE_CHANGESET_DATA`.
- Keep FTS5, virtual tables and generated columns out of authoritative state.
- Ack semantics: **queued per logical commit, durable per tick**. `process`-mode
  ack is defined at the outer `COMMIT`, not earlier.
- Handle each conflict class explicitly (`ConflictAction`) rather than letting
  the default silently pick.

**Rejected.** WAL/page shipping (Litestream/LiteFS style) — couples replicas to
page layout and SQLite version. Statement shipping — requires deterministic SQL
and a statement log. One session per batch — cumulative changesets cannot give
one delta per commit. Changesets for migrations — DDL is not captured.

**Consequences.** No per-logical-commit process-crash durability without giving
up group commit. A durable cell may not rely on no-PK, virtual or FTS5 tables
for authoritative state. Migration replication is SQL execution, so a bad
migration is a replicated bad migration; the schema-version gate is the guard.
Per-tick changeset cost must be measured before scaling. SQL cells and their
replication ship in `crates/rt-cells/src/sql`.

## ADR-0014 — A zone's apex and wildcard own their addresses, not the apps

Status: accepted · 2026-10-22 · affects: [`cloud-contracts.md`](../deploy/cloud-contracts.md) §3.2

**Context.** The DNS compiler derived an `A`/`AAAA` pair for every enabled app host. The live production zone does not work that way: `example.com` publishes `example.com` and `*.example.com` from the `@web` node, and an app host such as `union.example.com` is answered by the wildcard. Seeding the graph from the live zone therefore could not pass the byte-equality gate — the compiler wanted to add address rows for hosts the wildcard already answers, and it duplicated the apex rows for apps whose primary host *is* the apex.

**Decision.** An app host that the zone already answers emits no address line:

- `host === apex` — the zone's apex `A`/`AAAA` already covers it;
- a strict subdomain of the apex when the zone declares a wildcard served by the **same** node that would supply the app addresses.

`dns: "alias"` is unaffected: a `CNAME` is more specific than the wildcard and is the app's explicit intent. An app that needs its own address under a wildcard zone writes an explicit record.

**Consequences.** The seed reproduces `dns-prod-seq42.data` byte-for-byte, and adding an app host under a wildcard zone no longer manufactures redundant DNS rows. Records that the live zone already carries for `auth`, `cv`, `git`, `requiem` and `k3` remain explicit in the seed (`shadow: true` where a derived candidate exists) until they are retired deliberately.

## ADR-0013 — The CLI resolves a node from local config; tokens stay local

Status: accepted · 2026-10-22 · plan: [`cli-config.md`](../deploy/cli-config.md)

**Context.** `jsrex deploy` and `jsrex cloud` require `--to` and a token flag on
every call. There is no client-side node inventory, so a URL is repeated instead
of named, and a token file is an untracked scratch file with no node, scope or
expiry. The word `--host` is already the app FQDN in `deploy`, so the remote
machine needs a distinct noun. FEMTA solved inventory and access with
`CONFIG.peers` and `femta access`; `.ssh/config` solved it with named hosts and
identity files.

**Decision.** Add a local **node** context layer. `nodes.json` holds non-secret
endpoints (`url`, `ssh`, remote signing key, aliases, tags); `tokens.json` and
`0600` token files hold credentials; a project `.jsrex.json` selects a default
node without storing secrets. `--node <name>` selects the endpoint and leaves
`deploy --host` meaning the app host. Token resolution is flags → env → the
node's token → its deploy token → the legacy `/tmp` file. Minting runs on the
node over SSH, so the private JWK never leaves it. The cloud graph remains the
server-side inventory; `jsrex node sync` pulls its non-secret node records into
local config and never touches tokens.

**Consequences.** Existing `--to`/`--token*` invocations keep working; `--to`
becomes optional only when a node is selected. The CLI gains `jsrex node` and
`jsrex token` commands and a precedence table that must be tested. Token files
are secrets with enforced `0600` modes and are never printed or exported. There
is no new server auth surface and no token-minting endpoint. A keyring backend
can later replace the token files behind the same store.

## ADR-0012 — Cloud intent is a cell, not a file in the repo

Status: accepted · 2026-10-22 · design: [`cloud-config.md`](../deploy/cloud-config.md)

**Context.** The live deployment is described by three hand-maintained sources:
the `SITES` table in `deploy.js`, the certificate plan in
`gateway/cert/domains.json`, and the zone data in the dnsrex cell. FEMTA had a
single `CONFIG.apps` map with tags from which DNS and certificates were derived,
but the map lived in the repository and its schema was implicit. That made the
repo authoritative and the derivation unrepeatable: a clean checkout could not
reproduce a node, and a node could not be backed up as a unit.

**Decision.** Move intent to a durable `cloud/main` cell on the node, carrying
five record kinds (`node`, `app`, `zone`, `cert`, `gateway`) with an explicit,
versioned schema. Apps still declare themselves in an `app.json` manifest inside
the bundle; the deploy node ingests it into the graph, but an operator-pinned
cell record wins on conflict. Routes, DNS zone text, certificate SAN sets, the
gateway table and the gated-host registry are pure, deterministic compilations
of the graph. Apps introduce namespaced capability tags (`@union:reader`) in
their `app` record; only an administrator assigns them, and roles remain sugar
over a tag-based effective-grant set. A `jsrex cloud` command inspects and edits
the graph and applies the derived artifacts through the existing authenticated
endpoints (`/_cloud` on the gateway, the dnsrex control protocol, the
certificate path unit). Whole-graph export and import are the backup and restore
path; no derived artifact is ever the authority.

**Consequences.** The repository loses `SITES` and `domains.json` as sources of
truth and keeps only bundles and their `app.json`. Operators need a cloud token
scope (`cloud:read`/`cloud:write`, `dns:write`, `certs:write`) in addition to
host scopes. Every derived DNS line is read-only; an explicit record that
collides with one must be marked as a shadow, which is what makes the first
migration byte-identical to the live zone. The compiler must reproduce
`js/test/fixtures/cloud/dns-prod-seq42.data` exactly, and `apply --dns` refuses
to publish on a mismatch. The graph must preserve ephemeral records, starting
with in-flight ACME challenge TXT records, or renewal breaks; the DNS compiler
therefore merges, it does not replace. Auth grows a derived grant catalog and a
403 path distinct from 401, so a signed-in user without a grant sees a denial
page instead of a login loop. A node without jsrex still has no graph: it is a
replica that receives compiled zones. The cell is the unit of backup and the
only thing a fresh node needs before bundles are pushed again.

## ADR-0011 — The I/O path moves to an io_uring-native runtime

Status: accepted · 2026-10-20 · plan: [`uring-safety.md`](./uring-safety.md)

**Context.** `rt-ring` owns all socket and file I/O as io_uring operations, but
the reactor parks the ring fd through Tokio's `AsyncFd`, i.e. epoll (CONTRACTS
§5). That park is the reason an idle loop needs a timer fallback and
spurious-wake heuristics, and completion-based semantics are being bolted onto a
poll-based driver. ADR-0010 makes operations own their resources until the CQE;
that discipline is the right foundation for a native driver rather than a reason
to stay on epoll.

**Decision.** The destination is an **io_uring-native runtime**: per-thread
reactors driven by `io_uring_enter(GETEVENTS, min_complete=1, EXT_ARG timeout)`,
with an eventfd for cross-thread wakeups and no epoll in the I/O path. The work
is sequenced after completion safety (ADR-0010) so the swap cannot land on
unsafe cancellation semantics, not deferred until some measurement justifies
it. The preferred implementation keeps `rt-ring`'s op table, arenas, multishot
re-arm and fixed files and replaces only the parker, behind
`PARKER=native|tokio`; a different runtime (monoio, then kimojio/glommio) is the
fallback if that cannot satisfy the feature or latency requirements. The JS
surface, op names and CONTRACTS §4 (one drain ⇒ one flush) do not change;
CONTRACTS §5 is amended when the native parker becomes the default.

**Consequences.** No epoll and no 16 ms idle floor in steady state; timers,
cross-thread wakes and cancellation move into the driver. Measurements select
the implementation and gate each milestone, but no longer decide whether to
migrate. Rollback is the feature flag or a binary revert.

## ADR-0010 — Operations own their resources until the CQE

Status: accepted · 2026-10-20 · plan: [`uring-safety.md`](./uring-safety.md)

**Context.** io_uring is completion-based while Rust futures are poll-based and
droppable. Dropping a future neither cancels the kernel op nor proves it
finished. Today `Pending` keeps kernel-pointed state until the CQE, but futures
do not own operations: `unwatch_op` can discard a completion whose payload refs
still live in `Inner::ready`, and close paths submit `Cancel` and then
immediately `close`/free/reuse the fd, slot, or arena. That leaks provided-buffer
slots and lets the kernel write into memory the runtime considers reusable.
Production showed the consequence: thousands of `CLOSE-WAIT` sockets after a
long run, and a listener that stops receiving once the shared recv ring is dry.

**Decision.** Adopt ringbahn's completion-safety discipline in `rt-ring`, not
ringbahn itself (it is unmaintained and predates multishot accept/recv,
provided-buffer rings and fixed files). Every submitted op is owned: its arena
refs, external mapping and fd stay owned by the reactor until its terminal CQE
is reaped. Cancellation is a state transition (`Cancel` submitted → target CQE
reaped), never a syscall plus an immediate free. `unwatch` never discards refs;
close is two-phase (`Closing` → quiesced → `Closed`) with a graveyard for late
CQEs. The runtime swap itself is decided in ADR-0011; only its mechanics are
out of scope here.

**Consequences.** More bookkeeping and new quiescing counters, but no dependency
and no JS-surface change. It removes a class of use-after-free and permanent
leak bugs and makes a later parker swap a driver change rather than a semantics
rewrite. Tests must cover drop-at-await points, cancellation storms, long-lived
connections and an fd/slot soak. The runtime swap itself is decided in
ADR-0011; only its mechanics are out of scope here.

## ADR-0009 — A deploy node is an opt-in serve primitive

Status: accepted · 2026-10-18 · extends ADR-0008

**Context.** ADR-0008 kept deploy explicit by making the operator compose
`serve` + `router` + `deploy` + `apps` in their own module. In practice that
reads as if the node must declare hosts and apps up front, which is the
package-manager shape ADR-0008 rejects.

**Decision.** Add `deployServe(options)` to `rt:deploy` (re-exported by
`rt:std`). It is still an ordinary primitive, not a runtime mode. It binds a
listener, opens the durable `apps/routes` table, replays persisted routes, mounts
the deploy endpoint, and falls back to the app table. Its options configure the
same pieces (`root`, auth, `path`, `routes`, `fallback`, `apps`, `load`, cell,
the `serve` transport options, and the fleet options `lease`, `placement`,
`certs`, `gc`); they never list hosts or apps. Apps enter only through pushes
or the existing table.

**Explicitly out of scope.** A default deploy daemon, a hidden listener, and
implicit host/app registration. `deployServe` is called by the operator and can
be composed manually with the same parts.

## ADR-0008 — Deploy is a bundle plus a route, not a package manager

Status: accepted · 2026-10-17 · API in CONTRACTS §3

**Context.** Serving several projects from one process meant hand-editing a
Host-router module and restarting. The runtime can already
bind TLS/SNI, forward parsed requests between runtimes (`Request.forward` /
adopt), run modules in workers, and keep durable state in cells. What was missing
was the join: upload a bundle, activate it at a hostname, and serve it without a
restart.

**Decision.** Deploy is a *transport for a bundle* and a *route table*, not a
package manager or a bundler. The developer brings a directory (already bundled
if they wanted a build step); `jsrex deploy` ships it and the node runs it.

- **Bundle** — `JSRX1` container: a JSON header (`host`, `entry`, `version`,
  `sha256`, ordered file list) followed by each file's bytes. The version is the
  SHA-256 of the concatenated bytes and is verified by the receiver.
- **Receiver** — `deploy()` in `rt:deploy` is an ordinary `(Request) -> Response`
  handler. The app mounts it wherever it likes (`router`), behind TLS and a
  bearer token; it stages files under `<root>/<host>/<version>`, writes the
  worker harness, and calls the app table. Nothing is global or implicit.
- **Runtime unit** — a deployed bundle runs in a **worker** (its own JS isolate
  and thread). The contract is a module exporting `fetch(Request) -> Response`
  (or a default export with `fetch`). A bundle with neither is served as static
  files from its own directory. One bundle never shares JS state with another.
- **Route table** — `apps` owns `host -> { version, entry, channel, worker }`.
  It is persisted in a cell (`class: 'apps', id: 'routes'`) so a restart restores
  the routes it was told to keep; the cell is the durable half, not a second
  database.
- **Activation is a swap** — a new version starts first, the host route flips,
  then the previous worker is shut down. In-flight requests on the old worker
  may be dropped; new requests always land on the new version. There is no
  hidden global and no replay of the entry module outside the worker.
- **Proxies** are in the router, not the deploy protocol: `router.proxy(host,
  target)` forwards through `fetch` (the upstream body is relayed as a stream;
  hop headers stripped).
- **Dependencies are bundle-local.** A bundle carries its `importmap.json` and
  vendored ESM files; the worker's loader anchors map targets to the bundle root
  and resolves bare specifiers through it. There is no `package.json` reader,
  version solver, registry client or CommonJS shim. The CLI rejects a map whose
  targets escape the bundle, are missing, or use a URL scheme; a dangling import
  fails worker startup with the loader error.

**Explicitly out of scope.** A registry of apps on disk that reloads by itself
(activation is `apps.load()` in code), certificate issuance (an opt-in
`createCertStore` can bind a host identity through `op_http_set_identities`,
but provisioning stays external; `reload` already exists), and any hidden
acceptor/worker pool for deploys. `deploy` never binds a listener.

**Consequences.** A node is a small module the operator writes: `serve` +
`router` + `deploy` + `apps`. The bundle contract is language-level, not
runtime-level; anything that exports `fetch` works. Isolation between apps is a
worker boundary — a scheduling boundary, **not** a security boundary (tenants
that need that get containers, CONTRACTS §6).

## ADR-0007 — Handoff is the routing primitive: descriptor plane vs. state plane

Status: accepted · 2026-10-17 · extends ADR-0001/0002 · API in CONTRACTS §3

**Context.** Worker topology is the strategy: a runtime accepts or parses, then
the developer decides whether to answer locally or push the *connection* to a
worker. An fd alone is only half a connection. Plaintext TCP whose protocol
state is entirely in the kernel can move with `SCM_RIGHTS`; TLS, HTTP/2, and an
upgraded WebSocket carry user-space state (rustls keys/sequence numbers, frame
assembler buffers, negotiated extensions) that an fd cannot express. Requests
are worse: the body is a `BufRef` into the sender's arena, which the receiver
cannot name.

**Decision.** Handoff has exactly two planes, and the API names which one it
uses.

1. **Descriptor plane** (`rt-ring::net::handoff`, `SCM_RIGHTS`). For transports
   whose state is in the kernel: accepted plaintext TCP before any user-space
   state exists, and bound UDP sockets. The sender keeps no copy; the receiver
   owns the fd.
2. **State plane** (process-global typed queues, no serialization). For
   stateful connections between runtimes **in the same process**: TLS/HTTPS
   connections (including upgraded `wss`), and cleartext h2c/HTTP-1.1
   connections. The receiver rebuilds only the reactor-bound parts: it allocates
   its own plaintext/transmit arena slots and submits `Recv` on its own
   `io_uring`. Rust values (`TlsConn`, `Assembler`, negotiated extensions) move
   as-is.

**Preconditions are refusals, never silent corruption.** A connection is
handoff-eligible only when all of its bytes are on the wire: no in-flight send,
empty cipher/plaintext queues, `rustls` has no pending records
(`wants_write == false`), no SSE subscription, and no HTTP/2 stream state. H2
and SSE connections are refused with a named error until a dedicated move exists.
Any reactor-bound `BufRef` is a precondition violation; it is never translated.

**Ownership.** Once handed off, the sender removes the connection and never
touches it again. The request that triggered the handoff is the sender's to
answer or deliberately drop (return `null`); the receiver serves the bytes that
arrive next. An upgraded WebSocket moves with its assembler and deflate state;
the sender's JS socket is closed and the receiver gets a fresh `ServerWebSocket`
over the same conn id.

**Requests are not the zero-copy unit.** The zero-copy routing path is the
connection, before parsing (`serve({ passTo })` or `passConnection`). When a
handler genuinely needs to forward an already-parsed request, it uses
`request.forward(channel)`: metadata and body are **copied** explicitly and the
response is relayed back. That copy is named and documented; it is never on the
hot path.

**Surface.**

- Plaintext: `server.passConnection(connId, channel)`, `serve({ passTo })`,
  `serve({ adopt })` (existing).
- TLS/HTTPS: `server.passConnection(connId, channel)` on the HTTPS handle;
  `serve({ adoptTls: channel }, handler)` binds no listener; `server.adopted()`
  yields `ServerWebSocket`s adopted in ws state.
- UDP: `socket.pass(channel)`; `await udp.adopt(channel)`.
- Requests: `await request.forward(channel) -> Response`;
  `for await (const call of adoptRequests(channel)) call.respond(response)`.

**Non-goals.** Moving a TLS/WebSocket connection between processes (would
require serializing live TLS keys), Node's `sendHandle`/`child_process` IPC
compatibility, and an implicit/global handoff bus. Channels are named explicitly
by the developer.

**Consequences.** Two registries with different failure modes, both explicit.
The state plane is in-process only, which matches jsrex's worker model. Every
refusal is an error value naming the offending state, so a topology bug surfaces
at the handoff instead of as corrupt bytes on the wire.

## ADR-0006 — XDP / AF_XDP as a jsrex surface (`rt:xdp`): pure-Rust `aya` + `xdp`, UMEM == arena

Status: proposed · 2026-10-17 · **opt-in** (feature-gated + privileged) · adds a track
to CONTRACTS §1/§2, reuses §4/§7.

**Context.** We want XDP and AF_XDP as a first-class surface: load and attach
pre-compiled eBPF XDP programs, drive BPF maps from JS, and — the point — expose
AF_XDP sockets whose **UMEM is a jsrex arena**, so received frames reach JS as
zero-copy `Uint8Array` views delivered in one batch per tick. This must hold the
house rules: shallow, pinned dependencies; zero-copy (ADR-0002); io_uring as the
single I/O path; plain ESM JS; files ≤ 400 lines; no `unwrap`/`expect`/`panic!`
in library code.

The one real dependency decision is the loader/socket library, and it is settled
by measurement, not recall. Two families exist:

- **C-binding family** — `libbpf-rs` / `libbpf-sys` / `libbpf-cargo` and
  `xsk-rs`. These bind a C `libbpf`/`libxdp`. Measured with `cargo tree`:
  `libbpf-sys 1.7.0` has `default = ["vendored-libbpf"]`, so the default build
  **compiles the bundled C libbpf from source** and its build script pulls
  `cc` + `nix` + `pkg-config` (link `libelf`/`zlib`); the `novendor` feature
  instead needs a system `libbpf-dev`. `libbpf-rs 0.27.2` is only 4 normal crates
  but sits on top of that C build. `libbpf-cargo 0.27.2` is a **build-time cargo
  subcommand** with **72** unique crates in its normal+build tree (`clap`,
  `tracing`, `serde`, `cargo_metadata`, `chrono`, `tempfile`…). `xsk-rs 0.11.0`
  is 6 normal crates but drags **two** C libraries, `libbpf-sys` **and**
  `libxdp-sys`.
- **Pure-Rust family** — `aya` (loader/async-capable) and `xdp` (xdpilone,
  AF_XDP). Measured: `aya 0.14.0` locks **23 packages** total (~22 transitive) and
  its only optional deps are `anyhow`+`nix` behind `test-helpers`; it pulls **no
  C library, no `bindgen`/`cc`, and no async runtime** (the whole tree is
  `object`/`gimli`-style byte munging plus `libc`). `xdp 0.8.0` is **one crate
  with zero dependencies** — “AF_XDP socket support without C dependencies”
  (`umem`/`rings`/`socket`/`mmap`/`slab`, raw `libc`-free syscalls). `aya-xdp` is
  **not published on crates.io** (it is a workspace crate inside the `aya` repo),
  so any “`aya-xdp`” dependency is a git/path dep — a reason to avoid it.

The measured numbers make the choice obvious against a shallow-dep rule: a
C-`libbpf` binding adds a build-time C toolchain and system `libbpf-dev`/`libelf`
the default build does not otherwise need, and `xsk-rs` doubles that with
`libxdp-sys`. `aya` + `xdp` keeps the tree pure-Rust and dependency-shallow.

**Decision.** Add a new crate **`rt-xdp`**, and build the surface on **`aya`**
(program load/verify/attach, BPF maps, BTF) plus **`xdp` (xdpilone)** (AF_XDP
UMEM/rings/socket). No C `libbpf`/`libxdp`, no `libbpf-cargo` build step, no async
runtime.

### Opt-in, gated on the host

`rt-xdp` is **never** on by default: it is a cargo feature (the default workspace
build stays pure-Rust and libbpf-free) **and** a privileged bootstrap. Enabling it
requires, at runtime:

- **Kernel support.** `CONFIG_BPF_SYSCALL=y` + `CONFIG_BPF_JIT=y` to load and
  attach XDP programs; **`CONFIG_XDP_SOCKETS=y`** for AF_XDP (a kernel built
  without it returns `EAFNOSUPPORT` from `socket(AF_XDP)`, as this dev box's
  `7.2.8` does); a NIC/driver with native-XDP support for `mode: 'native'`
  (generic/SKB works on any device, including `lo`).
- **Capability flags.** `CAP_BPF` + `CAP_NET_ADMIN` to load/attach (AF_XDP also
  wants `CAP_NET_RAW`), or simply run as root. With the caps absent the runtime
  **refuses at startup with a clear message**, rather than failing op-by-op.
- **Black-box eBPF objects.** Programs are compiled out-of-band (`clang -target
  bpf` + `llvm-strip`, both already present); jsrex loads the ELF and never
  generates eBPF.

See *POC* below for exactly what is provable on a given host without these.

### UMEM == arena

AF_XDP wants one contiguous, page-aligned, kernel-registered region (the UMEM)
carved into `chunk_size` frames, plus four single-producer/single-consumer
descriptor rings (FILL, RX, TX, COMPLETION). That is the same shape as an
`rt-ring` arena: `AlignedMem` (page-aligned heap) with `count` slots of `slot`
bytes, exposed to V8 once as an arena `ArrayBuffer`. So the mapping is direct:

- The UMEM **is** an `rt-ring` arena (`register_arena(slot = chunk_size,
  count = frame_count)`), and JS aliases its `ArrayBuffer` **once**. Where
  `xdp`/xdpilone insists on owning its `mmap`, its region is instead registered as
  an **external arena** (`Reactor::register_external`) — either way JS aliases one
  buffer and every frame is named, never copied.
- A received frame is `BufRef { arena: umem, offset: addr - umem_base, len:
  rx_desc.len }`. JS materializes `new Uint8Array(arenaBuffer, offset, len)` — the
  existing CONTRACTS §7 path, zero memcpys.
- **FILL/COMPLETION** are the kernel's producer and consumer against the UMEM
  addresses; **RX/TX** carry `struct xdp_desc { addr, len, options }` where `addr`
  is a UMEM address. Descriptor-ring geometry (`XDP_MMAP_OFFSETS`) is read once at
  open; ring sizes are set via `XDP_RX_RING`/`XDP_TX_RING`/`XDP_FILL_RING`/
  `XDP_COMP_RING` and must be powers of two.
- **Re-arm mirrors the provided-buffer ring.** Consumed RX frames are refilled by
  appending their UMEM addresses to the FILL ring — a **bulk tail advance, no
  syscall** — exactly as `rt-ring` re-arms recv slots in one pass. Re-arm happens
  once per `reclaim`/tick, when a frame's refcount reaches zero (ADR-0002), never
  per frame.

### Batch-per-tick delivery and the signal model

An `impl rt_signals::Source` owns the `Xsk` handle. Its `poll` (called once per
tick) drains **every** ready RX descriptor into a `Vec<BufRef>` and, if any
arrived, bumps the socket cell’s version via `Signals::set`. JS drains the whole
thing through the existing `op_sig_drain` and applies it inside **one `batch()`**
— one CQ drain ⇒ one effect flush (CONTRACTS §4). No frame wakes JS alone.

### Where io_uring fits — and where it does not

**io_uring does not drive the AF_XDP packet rings**, and this is stated plainly
because it is the common misconception. AF_XDP is its own kernel data plane:
four mmap’d descriptor rings the *application* produces into and consumes from
with plain memory writes plus ring-tail publication; **there is no io_uring
opcode for AF_XDP.** io_uring’s only legitimate role is the one `rt-ring`
already plays — **readiness** — watching the AF_XDP fd (`AsyncFd`/`poll`) so the
reactor knows to run the `Source::poll`, and providing the tick on which the
batch is formed and the FILL ring re-armed. Netlink (link/queue enumeration for
attach) is likewise a control-plane `op_ring_*`/socket concern, not a packet ring.
If a TX kick is needed, it is AF_XDP’s own wakeup, not a ring submission.

### XDP attach modes and BPF maps

- **native** (driver hook) needs a NIC that supports it; **generic/SKB** runs in
  the network stack above the driver — works on any device including `lo`, at
  lower throughput; **offload** needs a smartNIC. `rt-xdp` selects via an explicit
  `mode` argument and never silently downgrades.
- **Maps from JS** go through `aya`’s map API (`Array`, `Hash`, `PerCpu*`, ring
  buffers…) exposed as `op_xdp_map_*`. Map access is **control plane**: small,
  low-rate key/value traffic, so a value copy is acceptable and explicitly named —
  it is *not* the zero-copy hot path, which is the AF_XDP data plane.

### Privilege model

Loading/attaching eBPF and binding an AF_XDP socket requires **`CAP_BPF` (≥ 5.8)
+ `CAP_NET_ADMIN`** (AF_XDP additionally wants `CAP_NET_RAW`). jsrex is, by
CONTRACTS §6, **a runtime for trusted code with no sandbox model**, so a
**privileged bootstrap** — run as root or start with a `--xdp` flag that asserts
and requires the caps — is **acceptable and intended**, and is stated here so no
one expects otherwise. It is *not* a capability-drop or sandbox design. If the
caps are absent the runtime refuses at startup with a clear message (mirroring
`rt-ring`’s kernel-version check), rather than failing op-by-op.

### Explicit non-goals

- **Transpiling JS → eBPF.** A compiler project in its own right (v2/v3); out of
  scope. Users supply an ELF compiled elsewhere (`clang -target bpf`); `aya`
  parses/verifies/loads it.
- **WASM-eBPF** and any in-runtime eBPF code generation.
- **AF_XDP zero-copy on unsupported NICs**, and **native/offload XDP** where the
  driver lacks it — on the dev NICs here (`r8169`, `mt7921e`) only generic XDP is
  even conceivable.
- **AF_XDP at all on kernels built without `CONFIG_XDP_SOCKETS`** (see POC).

### The op set and the JS surface

`rt:xdp` owns a **new `op_xdp_*` prefix** (a deliberate CONTRACTS §2 edit, since
adding a prefix requires editing the contract):

```
op_xdp_prog_load    op_xdp_prog_attach   op_xdp_prog_detach
op_xdp_map_open     op_xdp_map_lookup    op_xdp_map_update   op_xdp_map_delete
op_xdp_xsk_open     op_xdp_xsk_bind      op_xdp_xsk_close    op_xdp_umem_register
op_xdp_rx           op_xdp_tx            op_xdp_drain
```

Only `rt-core` would register them. The JS surface would be `js/rt/xdp.js`,
async-iterator style — `for await`, **no callbacks** — matching the house idiom:

```js
import { loadXdp, attachXdp, bpfMap, xdpSocket } from 'rt:xdp'

const prog = await loadXdp('./filter.bpf.o')            // aya parses + loads
await attachXdp(prog, { iface: 'lo', mode: 'generic' }) // needs CAP_*

const sock = await xdpSocket({ iface: 'lo', queue: 0, frames: 2048, frameSize: 2048 })
for await (const frame of sock.frames) {                // Uint8Array views over the UMEM arena
  if (is_ipv4(frame)) sock.tx(frame)
}
```

### Crate layout and dependency direction

`rt-xdp` is a new **API-layer** crate: it sits **above `rt-ring`** (arena, fd
readiness, the tick) and depends on **`rt-signals`** (to implement `Source`); like
`rt-net` it depends on no other internal crate in the data path and is
engine-free. `rt-core` depends on `rt-xdp` and registers the ops. This keeps the
one-way, acyclic direction of CONTRACTS §1 intact:

```
rt-signals   rt-ring                 (base)
    │           │
    └─────┬─────┘
          ▼
  rt-net  rt-xdp  rt-io  rt-os …     (API layers)
```

**Rejected.** A C `libbpf`/`libxdp` binding (`libbpf-rs`/`libbpf-sys`/
`libbpf-cargo`, `xsk-rs`): the default build then needs a C toolchain plus
system `libbpf-dev`/`libelf`, violating the shallow-dep rule and the “default
workspace builds in seconds” posture. `libbpf-cargo` as a build step
(72-crate subcommand). `aya-xdp` as a dependency (unpublished; git/path only).
Driving AF_XDP through io_uring (there is no such opcode). A JS→eBPF compiler.

**Consequences.** The kernel data plane for XDP/AF_XDP is AF_XDP’s own mmap’d
rings, so the runtime gains a **second, non-io_uring data plane** — a deliberate,
scoped exception, exactly analogous to how `rt-ring` already treats provided
buffer rings as memory the kernel writes directly. io_uring remains the single
I/O path *for everything that is I/O*; AF_XDP is a memory-mapped queue, not a
syscall loop. `xdp`(xdpilone) being dependency-free and `aya` being pure-Rust
keeps the tree honest. The real risk is **driver/kernel variance** (attach mode,
ring geometry, wakeup semantics) and the fact that the killer feature — AF_XDP
zero-copy — cannot be exercised on this dev box at all (below).

**Pins.** `aya = 0.14.0`, `xdp = 0.8.0` (exact pins to be recorded in
`contracts.md §5` on acceptance; both pure-Rust, no C, no async runtime). eBPF
objects are produced out-of-band with the already-present `clang` (`-target
bpf`, `llvm-strip`).

**POC / what can be validated where.** Measured on this machine
(kernel `7.2.8`, `CapEff = 0`, `unprivileged_bpf_disabled = 2`):

- `socket(AF_XDP)` returns **`EAFNOSUPPORT` (97)** — this kernel is built with
  **`# CONFIG_XDP_SOCKETS is not set`**. AF_XDP is *compiled out*, a stronger
  blocker than privilege: it cannot be demonstrated here even as root without a
  kernel rebuild. Any AF_XDP spike on this box stops at `socket()`.
- `BPF_MAP_CREATE` and `BPF_PROG_LOAD(XDP)` both return **`EPERM`** as expected
  (`CapEff = 0`, unprivileged BPF permanently disabled), though `CONFIG_BPF_SYSCALL`
  and `CONFIG_BPF_JIT` are `y` — so eBPF is present but gated on privilege.
- **Provable here without privilege:** the UMEM/ring **arithmetic and layout**
  (chunk/frame indexing, `XDP_MMAP_OFFSETS` geometry, FILL/RX/TX/COMPLETION
  producer/consumer indices, power-of-two validation, `BufRef` offsets), the
  `rt-ring` arena → JS `ArrayBuffer` aliasing and `BufRef`→`Uint8Array` view path,
  and the batch-per-tick `Source`/`op_sig_drain` plumbing — all as pure unit tests
  and a scratch spike outside the repo.
- **Needs a supported NIC + root (`CAP_BPF`+`CAP_NET_ADMIN`):** a live generic-XDP
  attach on `lo`, a real `bpf()` map round-trip, and — on an AF_XDP-capable
  kernel/driver — the full copy-mode receive, and zero-copy only on a NIC that
  supports it. None of that is attempted here.

## ADR-0005 — HTTP/2 framing is in-house (server and client); DATA is an arena `BufRef`

Status: accepted · 2026-10-17 · amends ADR-0001 (both sides).

**Context.** Zero-copy (ADR-0002, CONTRACTS §7) requires the HTTP/2 server request
body to arrive as a `BufRef` into the plaintext arena, exactly as the HTTP/1.1
server path already does. But the `h2` crate can only ever hand out owned `Bytes`:
`RecvStream::poll_data` returns data that `frame::Data::load` stored from the
codec's own `BytesMut`, filled through `AsyncRead`'s copy interface. There is no
API to inject caller memory, so `h2` is an inherent copy — the last one in the
HTTP/2 server path.

**Decision.** Replace `h2` on the **server** side with an in-house HTTP/2 framing
+ connection layer (`crates/rt-http/src/http2/{frame,settings,flow,stream,conn,recv,send,hpack}.rs`)
that parses frames in place out of the connection's plaintext-arena slot and
stages the body as `BodySource::Ref(buf)` — no `to_vec()` on the common path.
HPACK is outsourced to `httlib-hpack` (+ `httlib-huffman`), a 2-crate tree; encode
uses the bounded subset (static table + literal-without-indexing), decode keeps
full per-connection dynamic-table state. `rustls` is unchanged.

**Superseding (client).** `h2` is now gone from the **client** too. The `fetch`
TLS-ALPN-`h2` and cleartext-h2c paths drive the same in-house layer: `http2/client.rs`
(plus its `send` submodule) is a synchronous connection state machine — emit the
preface + SETTINGS, one request on stream 1, decode the response with the shared
HPACK codec, replenish the peer's flow-control window as DATA is consumed —
polled once per tick by the reactor, exactly like `H2Server`. It is not a
`Future`, so the `h2` crate's `tokio::io::AsyncRead`/`AsyncWrite` transport bridge
(`http2/io.rs`) and the `TickWaker` are deleted. Request headers are built
directly into an HPACK field block (`:method`/`:scheme`/`:authority`/`:path` plus
lowercased caller headers, connection-specific headers dropped) instead of via
`http::Request`; response reason text is synthesized from a status table
(`http2/status.rs`). `rt-http` no longer depends on `h2`, `http`, `bytes`, or
`tokio`'s `io-util`.

**Rejected.** Keeping `h2` (its copy violates ADR-0002); hand-rolling HPACK
(security-critical, and the vetted crate is two dependencies).

**Consequences.** Both sides own their framing: no third-party HTTP/2 crate
remains **anywhere** in the tree — `h2` and `http` are gone even as
dev-dependencies. The real risk is flow-control + HPACK correctness, seeded on
the server side by an ALPN-`h2` exchange driven from a committed
prior-knowledge wire fixture (`crates/rt-http/src/tests/alpn.rs`) whose response
is decoded with the third-party `httlib-hpack`, plus the h2c/http2 round-trips
(our client against our server). The `rt-core` `serve_answers_http1_and_http2`
engine test drives the runtime's own `fetch` client over ALPN `h2` against a real
`serve()` — no external client. GOAWAY emission, `MAX_CONCURRENT_STREAMS`
enforcement and PRIORITY remain minimal.

**Pins.** `httlib-hpack` `0.1.3`, `httlib-huffman` `0.3.4` (exact pins in
`contracts.md §5`).

## ADR-0004 — HTTP/3 over io_uring: `quinn-proto` + `h3`, never `quinn`/tokio-socket

Status: accepted · 2026-10-17 · extends ADR-0001 to QUIC.

**Context.** HTTP/3 needs QUIC. The turnkey Rust stack is `quinn` + `h3-quinn`,
but `quinn` owns a `tokio::net::UdpSocket` (`quinn-udp`) and drives all QUIC I/O
through tokio's reactor. Adopting it would repeat exactly the mistake ADR-0001
rejected for HTTP/S: a second I/O world beside the io_uring ring, bypassing the
"the kernel talks to JS in batches" invariant (CONTRACTS §4).

**Decision.** Drive `quinn-proto` — the pure, runtime-free QUIC state machine
(no tokio, no `openssl`; `rustls` only) — directly on `rt-ring`'s UDP ops, and
put `h3` (HTTP/3 framing + QPACK) on top.

- **Transport.** `rt-ring` supplies everything: `net::udp_bind`, a multishot
  `Op::RecvMsg` over a dedicated provided-buffer group (a full datagram per slot,
  source address in the reserved name field), `Op::SendTo` from a transmit arena
  `BufRef`, and the reactor's tick. No `rt-ring` change was needed.
- **Timers & transmit.** `quinn-proto` is sans-I/O: we call `Endpoint::handle`
  for each datagram, `Connection::{poll_transmit,poll_timeout,handle_timeout,poll}`
  on each tick, and `Endpoint::{accept,connect}` to open connections. Per tick the
  driver receives a datagram batch, polls each connection's h3 task once, then
  drains `poll_transmit` back out through the ring. Timers fire on the tick's
  `now` (the loop runs quic sources on the fixed cadence `op_core_poll_sources`
  already forces for HTTPS).
- **The h3 adapter.** `h3::quic::{Connection,OpenStreams,SendStream,RecvStream,BidiStream}`
  (public; `h3-quinn` implements them over `quinn`) are implemented over
  `quinn-proto`'s **synchronous, borrow-based** streams: a handle owns
  `Rc<RefCell<Connection>>` + a stream id and borrows the connection briefly per
  poll — the same discipline `rt-http`'s `http2/io.rs` uses for `h2`. Each
  connection is a self-contained async task (owning its `h3::Connection`, so no
  self-reference) polled once per tick with a `TickWaker`; responses reach it over
  `tokio::sync` channels, which are `sync`-only and pull no I/O backend.
- **The unavoidable copy.** QUIC encrypts and decrypts whole datagrams, so a
  sans-I/O stack must hand `quinn-proto` owned ciphertext: inbound datagrams are
  copied **once** from the ring arena into a `BytesMut`; outbound ciphertext is
  copied **once** from `quinn-proto`'s transmit buffer into a transmit arena slot
  (then the kernel sends it in place). These are the only copies on the transport,
  and they are ciphertext, never payload. JS-visible payload is handed over as a
  **`Uint8Array` view**, not a copy: what `h3` yields from a QUIC stream is staged
  **once** into a runtime-owned native buffer (`register_stream_chunk`) and JS
  aliases it (CONTRACTS §7) — the same owned-chunk path the TLS/HTTP-2 fetches use.
  A view over the *original* kernel buffer is impossible here: `quinn-proto`
  reassembles out-of-order datagrams into an owned, refcounted `Bytes`
  (`connection::streams::recv::Chunks::next` → `Chunk.bytes`; exposed by `h3` as
  `recv_data`'s `impl Buf`), which has no arena provenance — the same inherent
  bound as the `h2` client. The one staging copy is named and off the hot path.
  On the **server** response side an arena-backed body (a `readFile` result, a
  registered chunk, or a forwarded `quicFetch` body) is leased and handed to the
  h3 send stream as a `Bytes` over that memory, so no payload `Vec` is built
  before QUIC encrypts it.

**Rejected.** `quinn`/`quinn-udp` (owns a tokio socket — the ADR-0001 conflict);
`h3-quinn` (it is the `quinn` adapter, so it drags `quinn` in); hand-rolling QUIC
(never).

**Consequences.** The QUIC state machine runs on the ring and inside the
batch-per-drain model; the reactor stays the single I/O path. `h3`'s async API is
driven tick-wise rather than by an executor — a little glue, full architectural
coherence. `quinn-proto` (38 transitive crates) pulls no tokio I/O; `h3`'s tokio
is `sync`-channels only. Certificates reuse the `rustls` pin. The client
**verifies the server by default**: it builds a `rustls` root store from the
Mozilla roots (`webpki-roots`) — or a caller-supplied `caPem` bundle — and
`rustls`'s default verifier checks both the certificate chain and the
`ServerName` presented in SNI. `quicFetch(url, { insecure: true })` is the
explicit opt-in back to accept-any, for loopback and self-signed dev only. An
in-flight client request carries a bounded deadline (default 30s, overridable via
`{ timeoutMs }`) and is reaped by the tick if it elapses, so an unanswered
request cannot leak a connection handle.

**0-RTT, migration, datagrams.** `quinn-proto` routes datagrams by destination
connection id and follows a peer address change when `ServerConfig::migration`
is on (the default); `rt-quic` therefore keeps the connection and reports the
new remote via `Server::connection_remotes`. 0-RTT is rustls-level: the client
sets `enable_early_data` and shares its `rustls::ClientConfig` session cache via
`ClientSession`, while the server sets `max_early_data_size = u32::MAX` only
under `ServeConfig::zero_rtt(true)`. Because a rejected 0-RTT attempt discards
the stream ids it opened, the client transparently retries the request once on a
fresh 1-RTT connection. HTTP/3 datagrams are not implemented: the vendored `h3`
exposes `enable_datagram` (it advertises the `H3_DATAGRAM` setting) but no
send/receive API, so wiring them would require a vendor API addition.

**Pins.** `quinn-proto` `0.11.19`, `h3` `0.0.8`, `rustls` `0.23.49`,
`webpki-roots` `1.0.12` (exact pins in `contracts.md §5`). Reversible: if we ever
accept a second I/O path, `quinn` can be reconsidered, exactly as ADR-0001 notes
for `hyper`.

## ADR-0003 — JSX is transformed inside the runtime's ESM loader

Status: accepted · 2026-10-15 · amends CONTRACTS §3.

**Context.** jsrex renders with vendored Preact, and Preact's first-class authoring
surface is JSX. But JSX is not JavaScript: V8 throws a `SyntaxError` on `<h1/>`,
and no engine flag changes that. Every runtime that "supports JSX" transforms it
somewhere: React via an **external** Babel/esbuild pass; Bun and Deno **inside
their own module loaders**. jsrex already owns its ESM loader
(`crates/rt-core/src/engine/loader.rs`), which is the only place a build-step-free,
first-class JSX can live without an external toolchain.

**Decision.** Transform JSX in the runtime's ESM loader, before V8 sees the source.

- **Scope.** `.jsx` files only. `.js`/`.mjs` are passed through untouched. An
extensionless import (`./App`) probes `App.jsx` (Deno/Bun behaviour).
- **Parser.** `oxc` (parser + JSX transform + codegen), pinned in lockstep.
**JSX only** — TypeScript syntax is a hard error; there is no type stripping.
- **Runtime.** The **automatic** runtime (the modern default). The loader emits
`import { jsx as _jsx, jsxs as _jsxs, Fragment as _Fragment } from 'rt:ui/jsx-runtime'`
(the transformer inserts it; there is no hand-written prelude). `rt:ui/jsx-runtime`
is a tiny adapter over vendored Preact's `h`/`Fragment`. Using a builtin `rt:`
specifier (not a filesystem path) is what makes it work in both dev (`js/` on
disk) and the packaged single binary (embedded assets): the loader resolves `rt:`
through `module_path`. Nothing under `vendor/` is modified.

**Rejected.** An external build step (contradicts "no build step"); TypeScript
(violates the zero-TS non-goal); a hand-rolled JSX parser (a maintenance and
edge-case liability for a transform that is on the critical path).

**Consequences.** The runtime knowingly gains a **compiler** — a deliberate,
scoped exception to the "no compiler" stance, confined to the loader and to
`.jsx`. `oxc` is an optional dependency behind the `engine` feature, so the
default workspace build stays fast and oxc-free. `html` (htm) remains the
zero-transform path.

**Pins.** `oxc_allocator`, `oxc_ast`, `oxc_codegen`, `oxc_parser`, `oxc_semantic`,
`oxc_span`, `oxc_transformer` at `0.163.0`; Rust toolchain pinned to
`nightly-2026-10-15` in `rust-toolchain.toml`. Exact pins in `contracts.md §5`.

## ADR-0002 — Zero-copy is a hard requirement; the arena/view model

Status: accepted · 2026-10-14 · supersedes the copy-based result path of the
Wave-1/2 prototypes. **Blocks HTTP/S (ADR-0001).**

**Context.** Benchmarking exposed per-packet memcpys that the prototypes
quietly kept: `rt-ring`'s `RecvSource::copy_out` copies every received packet
out of the provided-buffer ring into a fresh `Vec`; `Op::Read` allocates a `Vec`
per read and its result is copied again into the ready queue; and `rt-core`
returns `Bytes(Vec<u8>)` which serde_v8 copies into a new `Uint8Array`. For a
runtime whose thesis is "the kernel talks to JS in batches", copying each
payload undercuts the entire point and caps throughput.

**Decision.** Make zero-copy the foundation of *every* data path.

- **Arenas.** The runtime owns page-aligned arenas registered with the kernel
  (io_uring buffer rings / fixed buffers). Each arena is exposed to V8 **once**
  as an external-backed `ArrayBuffer`.
- **Results are references.** Native ops never return payload bytes; they return
  `BufRef { arena, offset, len }`. JS materializes a `Uint8Array` **view** over
  the arena `ArrayBuffer` (`subarray`) — no copy.
- **Lifetime = epoch + explicit release.** A buffer is re-armed only when its
  refcount is zero. A view is valid until released or, at worst, the end of the
  next tick. Retaining a view past that requires an explicit, named `retain()`,
  which copies — the only place a copy is permitted, and never on a hot path.
- **TX.** Writes/sends carry a `BufRef` into an arena; the kernel reads in place.
- **Files.** `readFile` is `openat` + an io_uring read into an arena slot,
  returned as an arena-backed `ArrayBuffer` (no `mmap`).
- **Signals** carrying bytes hold `BufRef`s, not copied arrays.

**Invariant.** Zero memcpys between the kernel and a JS-observable view on the
recv/read hot paths. Any copy is explicit, named, and off the hot path.

**Consequences.** A full rework bottom-up — `rt-ring` → `rt-core` → every API —
with a more involved (but bounded) lifetime story. Benchmarks must assert copy
counts, not just throughput.

## ADR-0001 — HTTP/S foundation: `rustls` + a transport-agnostic HTTP/2 state machine, not `hyper`

Status: accepted · 2026-10-14 · the `rustls` and no-`hyper` decisions stand;
ADR-0005 replaced the `h2` crate with in-house framing on both sides.

**Context.** We need TLS for HTTP/S, and HTTP/2 after that. Two foundations were
on the table:

- **`hyper`** — the fastest turnkey Rust HTTP stack, HTTP/1.1 + HTTP/2,
  battle-tested. But it owns its transport: it drives `tokio` `TcpStream`s
  directly. Adopting it would route HTTP through tokio's I/O, *bypassing the
  io_uring reactor*, and split the runtime's I/O into two worlds — breaking the
  invariant that says the kernel talks to JS in batches (CONTRACTS §4).
- **`rustls` (+ a transport-agnostic HTTP/2 state machine)** — `rustls` is the
  fastest, best-maintained Rust TLS and is **transport-agnostic**: it is a
  byte-stream state machine, so it wraps our ring-native TCP without owning it.
  `h2` was the first such HTTP/2 state machine (ADR-0005 later replaced it with
  in-house framing for the same reason).

**Decision.** Keep `rt-net`'s ring-native HTTP/1.1 as the transport path. Add
TLS via `rustls`, and use a transport-agnostic HTTP/2 state machine instead of
`hyper`. Everything stays on the reactor and inside the batch-per-drain model.
The new layer lives in a new `rt-http` crate (Track K) sitting above `rt-net`.
The first implementation used the `h2` crate; ADR-0005 has since replaced it
with in-house HTTP/2 framing, so neither `h2` nor `http` is in the tree.

**Rejected.** `hyper` (transport-ownership conflict with the io_uring core);
hand-rolling TLS (never hand-roll TLS — `rustls` is the best available).

**Consequences.** We write the TLS record-layer glue over `rt_ring` streams
ourselves — `rustls` does the crypto and protocol, we do the read/write. A little
more glue than `hyper`; full architectural coherence and one I/O model.

**Pins.** `rustls`, `rustls-pemfile`, `webpki-roots` — exact pins recorded in
`contracts.md §5`. This decision is reversible: if we ever accept a second I/O
path, `hyper` can be reconsidered.
