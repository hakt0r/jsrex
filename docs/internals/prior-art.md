# Prior art for the runtime — delta → femta → femta-go, and celld

Runtime-level lessons from the owner's earlier systems plus the model we borrow
from [celld](https://github.com/denoland/celld) (Apache-2.0). Application-level
borrowings (auth, CMS schema, editor) belong to the consumer, not the engine.

## Lineage (corrected)

- **delta** — the precursor: a config-as-code framework (core/app/auth/KV/
  secrets/DNS) as a composite monorepo.
- **femta** — built after delta: the daemon/object-store/router, reusing the
  same **JS auth layer** (`delta/lib/auth`: `opaque/`, `scram/`, `totp/`, `pow/`,
  `pkce/`, `session.js`, `secrets.js`) and adding `server/access.js` (an Ed25519,
  host-scoped deploy token).
- **femta-go** — the Go reimplementation of that auth stack wrapped around a
  small CMS server.
- **celld** — the durable-object model jsrex adopts: a named cell with its own
  SQLite database, a single owner, a replicated log, and hibernating
  WebSockets. No consensus service, no membership protocol.

The auth lineage is one design with JS and Go implementations; it is an
application/library concern (see the rexblok prior-art note), not part of the
engine.

## FEMTA — daemon / object store / router

**Model.** One `object` record keyed by `FNV64(method:host:path)`; static files
and executable workers share the record shape; `tag`, `ttl`, `temporary`,
`modules`. **Execution.** Workers are `import()`ed into the daemon process (no
isolate, no limit); Deno Web Workers per CPU with `reusePort`. **Routing.**
preware → parse → WS → push → object → postware; middleware is indexed but
never invoked; exact match only. **Ops.** Spawn-before-kill supervisor, config
watchdog, DNS/ACME/SNI, push-to-deploy, Ed25519 host-scoped JWTs.

**Borrow into the runtime**

- The tiny `STORAGE` contract (`get/set/delete/drop/clear/all`) extended with
  `open/wake`, `commit(seq, cv)`, `evict`, `snapshot`. That is the cell store
  interface.
- Explicit `drop` (evict) versus `delete` (destroy) — a parked cell is not a
  deleted cell.
- `meta/<hash>` + `blob/<hash>` separation and temp+rename streaming for large
  values.
- Lifecycle hooks (`init`/`on_wake`/`on_commit`/`on_evict`) as the cell-class
  registry.
- Daemon supervisor semantics; integrated DNS/ACME and per-host SNI;
  host-scoped tokens.
- URL-derived identity is a useful **application** pattern (a CMS already puts
  the space in the URL); the runtime only needs `CellId { class, id }`.

**Drop**

- In-process tenant module import (no isolate/limit/cancellation).
- WAL-as-durability (no fsync, sequence resets, half-writes cannot complete).
- Exact-match-only routing, the dead middleware phase, FNV64 route keys.
- Multi-process `reusePort` over a shared store with no cross-process lock.
- The "content-addressable" label — it was route-addressed, no body dedup.

**Gap vs celld:** lease/epoch/fencing, replicated log segments,
snapshot+replay, hibernating WebSockets, queue/cron/workflow,
migrations-on-wake. This is the layer `docs/data/durable-objects.md` defines.

## DELTA — config-as-code, KV, secrets, DNS

**KV** is file-per-key JSON: no CAS, no multi-key transaction, per-key TTL
ignored, indexes in-memory. `DistributedKV` is fire-and-forget broadcast plus a
forceable in-memory lock — **not** replication. **Config** is a git-tracked JSON
repo (`NODE`/`APP`/`USER` as KVs, schema-on-write), with no watcher or event
graph. **Secrets** are secretbox + systemd-creds, with a fallback that
regenerates the key (bug). **DNS** is a config→djbdns projection with a stub
reconciler.

**Borrow into the runtime**

- Config-as-code as a validated control plane (placement, hosts, flags) for a
  fleet; component schemas stay in the consumer.
- Hostname/tag → service routing (exact → wildcard → `*`) as an application
  edge pattern.
- Hashed token records and content-addressed SHA-256 blobs as a shape.
- DNS as a projection of cell metadata.

**Drop:** `DistributedKV` as replication; file-per-key storage; ignored TTL/GC;
non-durable indexes; stateless workers pretending to be durable actors; the WS
proxy; `mq` as a durable queue; boot-time module graph as a cell graph.

## Auth — not a runtime primitive

delta/femta JS and femta-go implement OPAQUE/SCRAM/TOTP/PoW + JWT + SQLite. The
runtime exposes WebCrypto (including PBKDF2/HKDF) and an HTTP server; everything
above that (password hashing policy, session/token schema, OPAQUE) is a consumer
decision. If OPAQUE is ever wanted in-tree it needs hash-to-curve and
arbitrary-scalar point operations that `subtle` does not expose — a small vetted
crate, not a hand-rolled curve. The concrete v1 auth decision is recorded in the
application plan.

## Decisions folded into the runtime

1. Cell store = the minimal `STORAGE` contract + `open/wake`, `commit(seq, cv)`,
   `evict`, `snapshot`; one interface, selectable backends.
2. Identity is `CellId { class, id }`; URL/host derivation is the consumer's
   choice.
3. One write path per cell: content, assets and code are records in the same
   log, scoped by the cell.
4. Config-as-code is a control plane for a fleet, not a second data store.
5. Leases, log segments, snapshot+replay and hibernation are adapted from
   celld (Apache-2.0); no consensus is built.
6. One commit emits one delta into the existing batch-per-tick pipeline.
