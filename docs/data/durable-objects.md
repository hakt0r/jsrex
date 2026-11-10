# Durable objects (`rt:cells`) — runtime design

Status: **S0 implemented for KV and SQL cells** (`crates/rt-cells`, `op_cell_*`,
`rt:cells`): open/wake, get/put/delete/scan, `commit(seq, cv)`, one-delta-per-commit
`watch`, atomic snapshot, evict, durable per-`CellId` leases with epochs, fencing,
stale-owner quarantine/resync, and replication primitives (export/apply segments,
`createReplicator`, peer-first `commit`).
**SQL cells ship** behind the `sqlite` cargo feature: a second cell kind whose
engine is chosen at creation, with a SQL surface over one SQLite database,
replicated as per-commit session changesets with migrations shipped as SQL text
([ADR-0015](../internals/decisions.md)).
**Remaining:** automatic peer discovery and consensus (the HTTP shipper,
retry/backoff and snapshot transfer ship; the runtime still does not choose
peers for you), a QUIC transport, queue/cron/workflow, hibernating sockets and
migrations-on-wake.
This is a jsrex runtime layer, not an application. A CMS is *one* consumer of it.

The runtime already has the reactive half — native cells, one CQ drain ⇒ one
effect flush, signals, workers, connection handoff. What it does not have is a
**durable** object with a commit log, an owner, and a wake/sleep lifecycle. That
is the gap this document defines.

## Why this belongs to the runtime

- **It is state that changes over time.** jsrex's thesis is "everything that
  changes is a signal". A durable cell that emits deltas into the same
  batch/tick is the natural extension; a second change-notification system
  would violate CONTRACTS §4.
- **It needs the I/O core.** Log appends, snapshots and fsync are io_uring
  operations. A durable store cannot be a sidecar that owns another I/O path.
- **It needs the handoff primitives.** A cell is single-owner. Ownership moves
  between runtimes, and hibernated sockets must survive that move — the state
  plane in ADR-0007 is the same mechanism.
- **It must not be a CMS.** Content schemas, Storyblok compatibility, the
  editor, and the image URL grammar are application decisions. They live in the
  consumer, not in `rt-core`.

## Surface

```js
import { cells, signal } from 'rt:cells'

const space = await cells.open({ class: 'space', id: 'acme' }) // wake or create
const cv = space.cv                       // signal<number>
await space.put('story:home', value)      // buffered
await space.commit()                      // append + bump cv (one log record)

const story = await space.get('story:home')
const rows = await space.scan('story:')

for await (const delta of space.watch('story:')) {
  // { added, updated, removed, cv } — one delta per commit, one batch per tick
}

await space.evict()                       // park; wake on the next event
```

A SQL cell is selected at creation and has a batch/query surface instead of
key/value ops. There is no interactive transaction: one `batch` is one atomic
commit and one `seq`/`cv`.

```js
const db = await cells.open({
  class: 'space',
  id: 'acme',
  engine: 'sql',
  migrations: [{ version: 1, sql: 'create table items (id text primary key not null, body text)' }],
})

await db.batch([{ sql: 'insert into items (id, body) values (?, ?)', params: ['home', 'hi'] }])
const { columns, rows, truncated } = await db.query('select id, body from items where id = ?', ['home'], {
  readOnly: true, // SQLite query_only: INSERT/UPDATE/DELETE/DDL fail
  limit: 100, // 0 = unlimited (native clamp 1..=10000); sets `truncated`
})
// blob params and results are `Uint8Array`; integers and reals stay numbers
```

KV pages and out-of-band inspection (no cell is created or locked to read it):

```js
const { rows, next } = await space.scanPage('story:', null, 100)
// rows: [[keyBytes, valueBytes], ...]; `after` is exclusive; `next` is the last
// returned key when more remain, else null

const info = await cells.stat('space', 'acme')
// { class, id, engine: 'kv'|'sql'|'unknown', dir, size, seq, cv, epoch,
//   openHandles, lockedBy, owner, quarantined, poisoned } or null
// seq/cv/epoch/owner/quarantined/poisoned are null unless open in this process
```

Administration and history (directory-backed cells only):

```js
const trashed = await cells.destroy('space', 'acme')
// { token: 'millis-nanos', class, id, at, dir } — the cell now lives at
// cells/.trash/<token>/cell with a hex `meta` sidecar. Refused with
// WouldBlock/'live handles' while any handle is open, WouldBlock/'locked'
// while another process holds the flock, and NotFound when it does not exist.

const back = await cells.restore(trashed.token)
// { class, id, dir }; NotFound for an unknown/malformed token and
// AlreadyExists if the target cell directory already exists

const entries = await cells.trash()
// [{ token, class, id, at, size }] newest first; malformed entries are skipped

const purged = await cells.purge({ before: Date.now() - 30 * 86_400_000 })
// { purged: [{ token, class, id, at, size }], bytes, kept }
// `{ token }` purges one entry (NotFound for unknown/malformed), `{}` purges
// every valid entry; `before` removes only entries with `at < cutoff`

const rows = await cells.list()
// [{ class, id, classDir, idDir, engine, dir, size, modified, seq, cv, epoch,
//    openHandles, lockedBy, owner, quarantined, poisoned, legacy }]
// one inventory pass; a closed cell reports null seq/cv/epoch and is never
// opened or locked just to be listed

await cell.applyFile('/var/lib/jsrex/uploads/segment.bin')
// reads and applies a segment or snapshot without a JS-side copy; dispatches
// on the JSEXSNAP magic

const applied = await cell.replaceSnapshot(snapshotBytes, expectedSeq)
// atomic compare-and-swap of the whole committed state. Refused with
// WouldBlock/'rewrite conflict' when the cell's seq is no longer `expectedSeq`.
// Pending writes are dropped, history is truncated to the new floor, and the
// lease survives. Used by the console to edit a cell that another handle has
// open: build a mutated snapshot from `exportSnapshot()` and swap it in.

const { commits, floor, seq } = await space.history(0, 100)
// one commit per persisted log record, ordered by seq, only seq > from,
// limit clamped to 1..=1000
// commits: [{ seq, cv, ops: [{ key, size } | { key, deleted: true }] }]
// keys are UTF-8 text; `size` is the PUT value length
```

`history` reads the on-disk log, not the in-memory `CellState.history`: a cell
that was opened just to inspect it starts with an empty in-memory history but
the persisted log still reports every commit. SQL cells report one commit per
log record with an empty `ops` list (SQL changesets do not carry per-key
operations); reserved lease keys never appear in `ops`.

`cells.open({ exclusive: true })` fails with `WouldBlock`/`already open` when a
live handle for the same `CellId` exists in this process; the default is `false`
and keeps the shared-handle behavior.

`appendFile(path, chunk)` in `rt:io` appends one buffer without truncating. The
console combines it with `applyFile` to spool a large upload chunk by chunk:
the request body never becomes a single JS buffer, and the native apply reads
the spooled file.

Migrations run after the owner holds its lease (a replica applies migration
records from the log and never executes them locally). On a fenced cell the
pending list is applied when `lease()` succeeds.

Keep the interface small and backend-neutral:

```rust
pub trait CellStore: Send {
    fn open(&mut self, id: CellId) -> io::Result<()>;
    fn get(&self, key: &[u8]) -> io::Result<Option<&[u8]>>;
    fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()>;
    fn delete(&mut self, key: &[u8]) -> io::Result<()>;
    fn scan(&self, prefix: &[u8], out: &mut Vec<(Vec<u8>, Vec<u8>)>) -> io::Result<()>;
    fn commit(&mut self, seq: u64, cv: u64) -> io::Result<()>;
    fn snapshot(&mut self) -> io::Result<()>;
    fn evict(&mut self) -> io::Result<()>;
}
```

Keys are opaque bytes. Documents, rows and blobs are encodings chosen by the
consumer. A read is a snapshot at a `cv`; a query is a scan (indices are an
optimization, not a second source of truth).

## Identity and ownership

```
CellId { class, id }        // class = app-defined namespace, id = stable key
```

An in-process cell handle is keyed by `CellId`. **Routing** (for example,
deriving a space from a hostname or URL) is an application concern; the runtime
only guarantees that one owner exists per `CellId` at a time.

Ownership is a lease in a fleet bucket, granted by a conditional write — no
consensus service, no membership protocol. This is the
[celld](https://github.com/denoland/celld) model (Apache-2.0); adapt its lease
protocol rather than inventing one.

### Leases and epochs (implemented, durable)

A lease is held per `CellId`, shared by every handle of that cell. `ttl` is in
milliseconds; `owner` is an opaque non-empty string. `epoch` is a per-cell
counter that starts at `0` and is persisted as a monotonic **epoch floor**. It
increments on every ownership change. A new owner always receives a strictly
greater epoch than every epoch ever issued in that cell's log, so a stale owner
can be fenced after an expiry, a reopen, or a replay.

```js
import { cells } from 'rt:cells'

const cell = await cells.open({ class: 'space', id: 'acme' })
const lease = await cell.lease({ owner: 'node-a', ttl: 30_000 })
// { owner: 'node-a', epoch: 1, ttl: 30000, expires_in: 30000, expiresAt: 1700000000000 }

const renewed = await cell.renew(lease)      // same epoch, new expiry
await cell.release(lease)

cell.epoch                                   // highest epoch observed in this log
await cell.owner()                           // live lease or null
```

- `lease({ owner, ttl })` succeeds when the cell is free or the same owner
  already holds it (which renews); a different live owner gets `AlreadyExists`.
- `renew(lease)` and `release(lease)` require the exact live `{ owner, epoch }`;
  a stale pair or an expired lease is `PermissionDenied`.
- `put_if` and `delete_if` verify the same pair in the same critical section as
  the mutation, so an ownership change cannot slip between check and write.
- Expiry is lazy: the next `owner`, `renew`, `acquire` or conditional write
  observes it. An expired lease is free, and the next acquisition increments the
  epoch.

#### Fenced commits

`cells.open({ class, id, fenced: true })` makes every commit require the live
lease; the default is `fenced: false`, which keeps `commit()` unchanged. A
fenced commit carries the pair as `commit({ owner, epoch })`, or as `commit()`
after the handle has tracked the pair from its own `lease()`.

- A fenced commit with no credentials is `InvalidInput`; a stale, expired or
  foreign lease is `PermissionDenied`.
- `put` and `delete` still buffer — the fence applies at `commit`, not at
  mutation. `put_if` and `delete_if` keep their same-critical-section check
  whether or not the cell is fenced.

The fence is opt-in because not every writer holds a lease: the deploy guard
store and `openApps` write without one. Opt in where a second writer or a
takeover can race the commit.

#### Lease record

Grant, renew and release are appended to the cell log as ordinary commit
records whose only op writes the reserved key `0x00jsrex/lease` (user writes and
scans never see keys under `0x00jsrex/`). The value is a deterministic
little-endian record:

```
version u8 = 1 | kind u8 (1 grant, 2 renew, 3 release)
epoch u64 | expires_at_ms u64 | ttl_ms u64 | owner_len u32 | owner utf8
```

`expires_at_ms` is wall-clock milliseconds since the Unix epoch, not an
`Instant`; `expiresAt` on the JS lease is the same number. Decoding validates
the version, kind, owner, positive epoch and deadline, and returns every
failure as an `io::Error` value. Release records carry `ttl_ms = 0` and
`expires_at_ms = 0`.

The state machine is the replication seam: `LeaseRecord` plus
`Cell::apply_lease_record` (and the replay path that uses them) apply records
in log order. Application is idempotent for an exact duplicate, and an older
epoch, a different owner at the same epoch, or a hold record after a release is
rejected as `InvalidData` rather than silently downgrading the fence. A future
log-shipper can feed the same records to a peer through this seam.

#### Clocks and recovery

- On open, a snapshot's latest lease record is restored, then later log records
  are applied on top; a cell with no lease records opens with epoch `0` and no
  owner.
- An expired lease restores as "no live lease" but its epoch stays in the
  floor, so the next grant is strictly greater.
- If the wall clock moves backwards, a lease whose recorded deadline is still
  ahead stays live (the preferred failure mode: converge on an owner rather than
  split ownership). A released lease is never resurrected because the release
  record is durable and owns the same epoch.
- Snapshot/compaction copies the reserved lease key with the rest of committed
  state, so replaying a log on top of a snapshot converges.

Rust surface (`rt_cells::Cell`, errors are `io::Result` values):

```rust
pub fn lease(&self, owner: &str, ttl: Duration) -> io::Result<Lease>;
pub fn renew(&self, owner: &str, epoch: u64, ttl: Duration) -> io::Result<Lease>;
pub fn release(&self, owner: &str, epoch: u64) -> io::Result<()>;
pub fn owner(&self) -> io::Result<Option<Lease>>;
pub fn epoch(&self) -> u64;
pub fn apply_lease_record(&self, record: &LeaseRecord) -> io::Result<()>;
pub fn put_if(&self, owner: &str, epoch: u64, key: &[u8], value: &[u8]) -> io::Result<()>;
pub fn delete_if(&self, owner: &str, epoch: u64, key: &[u8]) -> io::Result<()>;
```

Ops: `op_cell_lease`, `op_cell_renew`, `op_cell_release`, `op_cell_owner`.
The lease replies include `expiresAt` (wall-clock ms); all previous fields are
unchanged. Conditional writes validate the lease in the same critical section
as the mutation.

### Process exclusion

A dir-backed cell takes `flock(LOCK_EX | LOCK_NB)` on
`cells/<class>/<id>/LOCK` for the lifetime of its handles; the lock is released
by `evict` or when the last handle drops. A second process opening the same
cell gets `ErrorKind::WouldBlock`, and the message names the pid holding the
lock.

- A `memory: true` cell has no directory and no cross-process lock; exclusion is
  the in-process one-owner invariant only.
- `cells.open({ exclusive: true })` turns the in-process invariant into a check:
  a live handle for the same `CellId` makes the open fail with
  `ErrorKind::WouldBlock` (message contains `already open`), and no handle is
  created or upgraded. The default keeps returning the shared handle.
- NFS is unsupported as a cell directory: `flock` semantics are not reliable
  there, and this lock is the guarantee, not a hint.

## Durability

- `commit` is one redb write transaction: the data ops, the deterministic
  commit record in the `log` table, and `seq`/`cv`/`floor` in `meta` commit
  atomically, and redb fsyncs it (`Durability::Immediate`). One commit still
  bumps `cv` and yields one delta.
- The `log` table is the replication source; redb's file format is never
  shipped. redb owns page-level crash safety and recovery.
- Records are grouped into segments and shipped:
  - one node: the object store (one round trip per segment),
  - two or more nodes: **peer first** (durable when a peer has it on disk),
    upload afterwards.
- Takeover recovers the local database, verifies the epoch/fence, restores
  snapshot + replay, then serves. A stale owner is fenced before the new one
  writes.
- Snapshots are logical reads of the data table; restore = snapshot + later
  segments.
- Exactly-once application is by `seq` + epoch.
- A failed redb write transaction aborts atomically: pending writes are kept
  for a retry and `seq`/`cv` do not move. A cell becomes **poisoned** only when
  compaction cannot complete; reads (`get`/`scan`/`export`/`watch`) still work,
  durable writes return an error naming the reason, and only a reopen recovers.

This is the one genuinely hard part. Port the proven protocol; do not design a
new one.

## Replication (implemented primitive)

A source cell exports its committed log as a **segment**; a peer applies that
segment through the same replay rules used on open. Lease records travel inside
the segment because they are ordinary commit records (the reserved key), so a
peer's owner and epoch fence follow the log without a second protocol.

```rust
pub fn export(&self, from_seq: u64) -> io::Result<Segment>;
pub fn export_snapshot(&self) -> io::Result<SnapshotExport>;
pub fn apply_segment(&self, bytes: &[u8]) -> io::Result<Applied>;
pub fn apply_snapshot(&self, bytes: &[u8]) -> io::Result<Applied>;
pub fn apply(&self, segment: &Segment) -> io::Result<Applied>;

pub struct Segment { /* from_seq, seq, cv, epoch, snapshot_required, records */ }
pub struct SnapshotExport { pub bytes: Vec<u8>, pub seq: u64, pub cv: u64, pub epoch: u64 }
pub struct Applied { pub seq: u64, pub cv: u64, pub applied: u64, pub epoch: u64 }
```

`export(from_seq)` returns every retained committed record with
`seq > from_seq`, in order, plus the source's current `seq`/`cv`. The cell keeps
`floor`: the highest seq pruned from the `log` table by `snapshot()` or by an
applied snapshot. When `from_seq < floor`, the log no longer retains part of the
requested range and `Segment::snapshot_required()` is true. The transport must
then call `export_snapshot()`, send that entire state, and continue from
`snapshot.seq`; the segment itself carries only the records still retained.

The segment header carries the sender's **lease epoch** at export time. A
receiver whose epoch is higher rejects the whole segment with
`resync required (local seq …, incoming epoch …)`, even when the segment carries
no lease record of its own; otherwise a partitioned old owner could inject
data-only records into the new owner's log. Records at or below the local `seq`
are still ignored idempotently.

`apply_segment` rejects a checksum mismatch, a gap, or a stale lease record with
`InvalidData`; records at or below the local `seq` are ignored idempotently.
Applying either writes every record to the local `log` and `data` tables in one
redb transaction (or to the in-memory backend's tables), and only then advances
`seq`/`cv` and emits the normal watch delta. An error leaves the cell untouched
(validation runs on cloned state, and the transaction aborts).

`export_snapshot` encodes the current `data` table with the existing snapshot
format (`JSEXSNAP`, version 1, CRC-32 body). `apply_snapshot` validates that
encoding, then in one redb transaction replaces the data table, clears the log
table, and restores `seq`/`cv`/entries and the lease record (hence the epoch),
and clears replay history. It rejects a snapshot whose `seq` is below the local
seq or whose lease epoch is below the local epoch, so a receiver never moves
backwards; equal values are accepted idempotently. Later segments continue on
top with the normal gap rules.

## Stale-owner quarantine

A cell that learns it has been fenced (a peer answers `resync required`) calls
`cell.quarantine(peerSeq)`: pending and in-flight writes are dropped and every
mutating path returns `rt-cells: cell is quarantined; resync required` until a
snapshot arrives. A quarantined cell accepts a snapshot whose `seq` is **below**
its local `seq` (the normal stale-snapshot guard is suspended for that one
operation), rewinds `data`/`log`/`seq`/`cv`/`floor`/lease to the peer's state,
and clears the quarantine. It never merges its divergent local log: the snapshot
is the only way back.

The JS cell drops the write owner when an applied segment or snapshot changes
the epoch, so a resynced owner cannot impersonate the new holder by reusing the
`{ owner, epoch }` pair it read from the peer.

### Segment wire format

```
magic[8] = "JSEXSEG\0" | version u32 = 1
from_seq u64 | seq u64 | cv u64 | count u32
repeat count: len u32 | crc32 u32 | body[len]
```

The body is the same deterministic record encoding the log uses
(`seq u64 | cv u64 | op_count u32 | ops`), with a CRC-32 over every record. The
encoding contains no timestamps or host data, so exporting the same range twice
yields identical bytes. A snapshot is a distinct wire kind: the existing
`JSEXSNAP` header (`magic[8] | version u32 | body_len u64 | crc32 u32 | body`).
The two formats are told apart by magic, so a receiver can accept either body
without an envelope.

### JavaScript surface

```js
import { createReplicator, createReplicaReceiver } from 'rt:cells'

const replicator = createReplicator({
  cell: source,                 // Cell
  from: 0,                      // cursor; defaults to cell.seq
  interval: 50,                 // poll interval in ms
  send: async (segment) => {    // segment is a Uint8Array
    await http.post(peerUrl, segment)
  },
})

replicator.cursor                // highest seq handed to send and acked
await replicator.flush(targetSeq) // resolves when cursor >= targetSeq
replicator.close()

const receive = createReplicaReceiver({ cell: peer })
await receive(segment)           // peer.apply(segment); returns { seq, cv, applied }
```

`Cell#export(fromSeq)` resolves to `{ bytes, fromSeq, seq, cv, count,
  snapshotRequired }` (the bytes are opaque; the metadata lets the replicator
advance its cursor without a second read). `Cell#exportSnapshot()` resolves to
`{ bytes, seq, cv, epoch }`. `Cell#apply(segment)` accepts a segment descriptor
or raw `Uint8Array` and updates `seq`/`cv`; when the bytes carry the snapshot
magic it delegates to `Cell#applySnapshot(bytes)`, so callers do not need to
inspect the kind. `Cell#applySnapshot(bytes)` also updates `seq`/`cv` and the
epoch floor.

### HTTP shipper and receiver

```js
import { httpReplicator, replicaHandler } from 'rt:cells'
import { serve, Response } from 'rt:net'

const token = 'shared-secret'
const replicator = httpReplicator({
  cell: source,
  url: 'https://peer.example',  // POST <url><path>
  path: '/_cells',              // default
  token,
  from: 0,                      // default; snapshot/cursor handled automatically
  retry: { attempts: 5, baseMs: 100, maxMs: 5000 }, // default
})

await replicator.flush(source.seq)
replicator.close()

const handler = replicaHandler({ cell: peer, token })
const server = serve({ port: 8080 }, (request) =>
  request.url === '/_cells' && request.method === 'POST'
    ? handler(request)
    : new Response('not found', { status: 404 }),
)
```

`httpReplicator` tails `cell`; each iteration calls `export(cursor)` and POSTs
the returned `Uint8Array` with `content-type: application/x-jsrex-segment` and
`authorization: Bearer <token>`. Network errors and 5xx/429 responses are
retried with exponential backoff plus jitter; 4xx responses (including 401) are
final. The cursor advances only after the receiver acknowledges with a 2xx, so
a send is retried at most until one ack and each acked seq is shipped once.
`close()` aborts the in-flight fetch and stops the poll loop.

`replicaHandler` verifies the bearer token (constant-time comparison), reads the
body, and calls `cell.apply(body)`, which accepts a segment or a snapshot. It
answers JSON `{ seq, cv, applied }`; malformed input is 400, an invalid or
missing token is 401, and a gap or stale snapshot is 409. Mount it as an
ordinary route (`router.post('/_cells', replicaHandler({ cell, token }))`) when
a router is in use.

### Transport contract

`send(segment) -> Promise<void>` is the whole transport seam, and the injected
path remains supported:

```js
const replicator = createReplicator({ cell, send: (bytes) => post(bytes) })
```

A send is complete when the returned promise resolves, which means the peer has
called `cell.apply(segment)` and the records are on its disk. Sends are
serialized; a segment is handed to `send` at most once after a successful ack,
and a failed send rejects `flush` without advancing the cursor, so a later tick
retries from the same point. When `export` reports `snapshotRequired`, the
shared replicator calls `exportSnapshot()`, sends that body first, and resets the
cursor to `snapshot.seq`. The HTTP transport is the shipped implementation;
QUIC is not implemented (the same `send`/`apply` seam would carry it).

### Peer-first durability

```js
await cell.commit({ peer: replicator })
```

The local commit lands first, then `commit` awaits
`replicator.flush(commit.seq)`. The promise therefore resolves only after the
peer acknowledged the segment containing that commit. Without `peer`, `commit`
behaves exactly as before. This is durability on a peer, not a consensus write:
there is no quorum, leader election, automatic peer discovery, or multi-region
ordering. If the peer is down, `commit` rejects even though the local write is
already durable; retrying replication (without re-committing) is the recovery
path.

### SQL cells (decided)

A SQL cell is one SQLite database per cell, with the engine chosen at creation;
KV cells are redb-backed and unchanged, so the two replication paths coexist. The
rules below are recorded in [ADR-0015](../internals/decisions.md) and ship in
`crates/rt-cells/src/sql`.

- One `Session` per logical commit, opened inside its `SAVEPOINT` and dropped on
  rollback. A session per batch is cumulative and cannot yield one delta per
  commit.
- Capture the changeset before `RELEASE` and write it to `_jsrex_log` in the
  same savepoint, so the data and the log row commit or roll back together.
- Attach only data tables; `_jsrex_log` is excluded. Every replicated table
  declares a non-NULL `PRIMARY KEY` — a table without one is silently skipped.
- Migrations are record kind 3: SQL text plus the resulting schema version.
  Replicas execute that SQL; DDL and `user_version` never travel in a
  changeset.
- Every `UPDATE` sets `cv`, so a conflict carries the base version and a
  divergence surfaces as `SQLITE_CHANGESET_DATA`.
- FTS5, virtual tables and generated columns are derived, never authoritative.
- Acks are queued per logical commit and durable per tick; `process` mode is
  defined at the outer `COMMIT`.

## Hibernation

- Idle cells are evicted by an idle timer or memory pressure.
- A hibernatable WebSocket client is parked with its state; on wake the cell
  rehydrates and the client reconnects (celld uses close code `1012` on
  hand-off). The existing connection-handoff state plane (ADR-0007) is the
  in-process half of this.
- Cells with active work or a live host socket are never shed first.

## Reactivity

- A commit writes the log record **and** emits one delta.
- Deltas are applied inside one `batch()` per tick (CONTRACTS §4) — one commit
  is one delta, never one callback per row.
- `rt:cells` exposes the delta stream; an application (for example a CMS)
  builds domain signals (`story`, `stories`) as `computed`s over it.
- SSE/WS reactive endpoints are fed from the same delta stream. There is one
  change path.

## Cell kinds and backends

A cell has one of two kinds, fixed when it is created. There is no in-place
conversion between them: a cell is KV or SQL for its whole life.

- **KV** — opaque bytes. The `CellStore` trait above (get/put/delete/scan) is
  this kind and only this kind. It is implemented as one `cell.redb` per cell
  (redb 4.4.0): redb owns the B-tree, MVCC snapshots, crash safety and fsync;
  the deterministic `log` table is the replication source. A Postgres 18+
  backend for large/HA tenants remains a future option (JSONB/GIN, skip scan,
  `uuidv7()`, virtual columns, the new AIO subsystem; drive via `libpq` or a lean
  client, never on the hot path).
- **SQL** — one SQLite database per cell, engine chosen at creation, with a SQL
  surface. `CellStore` is bytes-only and does not describe this kind.
  Replication is logical per-commit session changesets, not segments; migrations
  are SQL text records. See [ADR-0015](../internals/decisions.md). Implemented in
  `crates/rt-cells/src/sql`.

A KV cell's backend is invisible to its consumer; a SQL cell's kind and engine
are selected visibly at creation.

## `rt:ffi` gaps (runtime work)

Needed to host sqlite3 / libpq / libvips without a native crate per library:

- string/buffer returns with caller-provided allocation,
- length out-params, pointer/struct layout, callbacks, variadics,
- zero-copy views over callee-owned pointers.

Until then, a Rust crate is the shortcut; it is not a reason to block the cell
layer.

## Isolation

Cells run inside a jsrex runtime. Isolation between tenants is **separate
containers/VMs**; jsrex deliberately has no sandbox (CONTRACTS §6). Giving each
cell its own worker/isolate is an option for a finer scheduling boundary, not a
security boundary, and is not the plan.

## Non-goals

- A consensus protocol.
- A CMS schema, Storyblok/Management API compatibility, an editor, or an image
  URL grammar (application concerns).
- Multi-region ordering.
- Resource quotas and scheduling limits (a host/container concern; opt-in later).
- A second event system beside signals.

## Prior art

See [`prior-art.md`](../internals/prior-art.md) for delta → femta → femta-go and the exact
celld gaps (`lease/epoch`, replicated log, snapshot+replay, hibernation,
queue/cron/workflow) that none of the prior art solved.

## Verification

S0 (shipped, `cargo test -p rt-cells` + the engine `cells` tests): commit → log →
snapshot → replay restores identical state; uncommitted reads; one commit =
one delta; two runtimes in one process share a cell and its watch stream;
evict → reopen.

Leases (shipped, `crates/rt-cells/src/tests/lease.rs`,
`crates/rt-cells/tests/lease_durability.rs` + `js/test/cells.smoke.js`):
acquire/renew/release, owner conflict, lazy expiry, stale owner/epoch rejection,
monotonic epochs across takeover, and lease-guarded conditional writes. The
durability suite covers grant/renew/release across reopen, expiry across reopen,
the immutable epoch floor, stale fencing after reopen, redb reopen and
reconstruction, and duplicate-record idempotence.

Replication (shipped, `crates/rt-cells/tests/replication.rs`,
`js/test/replication.smoke.js` and `js/test/replication_http.smoke.js`):
export/apply round-trip into a fresh cell, incremental segments, gap and
checksum rejection, idempotent duplicates, stale lease rejection without
partial application, an applied segment surviving reopen, two cells converging,
at-most-once sends, `flush` waiting for an ack, and `commit({ peer })`
resolving after the ack (and rejecting on send failure). Snapshot coverage adds
round-trip and reopen, stale-seq and stale-epoch rejection, the post-prune
`snapshotRequired` signal, and segments continuing on top of a snapshot. The
HTTP smoke covers a late joiner receiving a snapshot then tailing segments,
retry on network/5xx failures, bearer rejection, gap rejection, and malformed
input.

Native safety (shipped, `crates/rt-cells/src/tests/safety.rs` + `js/test/cells.smoke.js`):
`exclusive` open refuses a live handle and succeeds after evict; `cells.stat`
inspects the directory and registry without creating or locking a cell and
reports `openHandles`/`lockedBy`/`engine` (state fields only while open);
`scanPage` pages with an exclusive `after`, merges pending writes and skips
reserved keys; read-only SQL (`query_only` under the connection mutex) rejects
INSERT/UPDATE/DELETE/DDL and `limit` stops after `limit + 1` rows with
`truncated`.

Administration and history (shipped, `crates/rt-cells/src/tests/trash.rs`,
`tests/history.rs` + `js/test/cells.smoke.js`): `destroy` refuses a cell with
live handles and one whose directory `flock` is held, atomically renames the
cell into `cells/.trash/<millis>-<nanos>/cell`, writes the lower-case hex
`class\nid\nat\n` sidecar, and makes `stat` return null; `restore` moves it back
(the target cannot already exist); `trash` lists entries newest first with a
recursive size and skips malformed entries; `purge` removes one token, entries
older than a cutoff, or all of them, and reports `{ purged, bytes, kept }`;
`history` reads the persisted log, returns PUT (`size`) and DELETE
(`deleted: true`) ops, filters `seq > from`, clamps `limit` to `1..=1000`, skips
reserved keys, and still reports commits after a reopen. SQL history returns the
commit sequence with empty `ops` (feature `sqlite`).

Inventory and streaming (shipped, `crates/rt-cells/src/tests/list.rs`,
`tests/apply_file.rs`, `crates/rt-io/src/control.rs` + `js/test/cells.smoke.js`,
`js/test/io.smoke.js`): `list` walks `<state>/cells`, skips `.trash`, decodes
the sanitized directory names, calls `stat` per cell, and returns one sorted
entry per cell without opening it; `applyFile` reads a segment or snapshot from
disk (dispatching on the magic) and updates the tracked seq/cv; `appendFile`
appends a chunk and creates the file when missing.

Remaining slices:

- Automatic peer discovery and consensus (quorum, leader election, multi-region
  ordering). Replication is still explicitly configured with a URL and token;
  the runtime does not choose peers for you.
- QUIC as a second transport over the same `send`/`apply` seam. Only HTTP is
  implemented.
- A two-node failover test over a real transport (kill the owner after a peer
  ack; the write survives takeover).
- Hibernation: a parked socket resumes without lost messages.
