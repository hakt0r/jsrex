# Cell administration console (`cells.example.com`) — design

Status: **R1–R8 implemented** · 2026-10-28 ·
runtime `67a8fb03` · blob replication is the only remaining slice.

A first-class operator console for every durable cell in the jsrex process:
inventory, inspect, query, watch, export, replicate and operate — behind the
same auth gate as every other app behind the host. It replaces the mental model of
"FEMTA's object inspector" with a real admin tool, not a JSON dump with a delete
button.

The console is a **normal app** deployed to `cells.example.com`. It does not add a
gateway route, a daemon or a second process. That is a consequence of the
runtime model, not a shortcut (§3).

## 1. What FEMTA had, and what this is instead

| Capability | FEMTA object inspector | `cells.example.com` |
| --- | --- | --- |
| List | flat object list | cells → class → keys/tables, searchable, filterable |
| Inspect | raw JSON | metadata, schema, key/value viewer, size/encoding guards |
| Query | none | read-only SQL console with schema sidebar and paging |
| Live | none | prefix watch with an SSE delta tail |
| Roles | one admin | viewer / operator / admin / sensitive, enforced per route |
| Safety | delete now | typed confirmation, managed cells read-only, export/import, audit |
| Replication | none | seq/cv, export/apply, snapshot, quarantine |
| Deploy | none | one-click bundle deploy from the editor (`@cells:admin`) |
| Audit | none | append-only per-cell action log, filters, reveal tracking |

## 2. What "fully fledged" means

- **Every cell, including the ones you should not touch.** Inventory is
  filesystem-driven, so a cell another process holds still appears, with its
  lock pid, instead of silently vanishing.
- **Schema-aware SQL.** Tables, columns, indexes, migrations and a read-only
  query console, not `SELECT *` into a `<pre>`.
- **Bounded everything.** A 10-million-key KV cell must not OOM the gateway.
  Pages, cursors, row caps and "truncated" are visible in the UI.
- **Live when it matters.** One SSE stream per watched prefix, one delta per
  commit, cancellable on disconnect.
- **Danger is a place, not a button.** Destructive operations live in a Danger
  tab, require the cell id typed back, and are audited before they run.
- **The operator can tell what is safe.** Managed cells (`apps/routes`,
  `cloud/main`, `auth/main`, `store/main`) are read-only in the console and link
  to the API that actually owns them.

## 3. Hard constraints (read this before designing a screen)

1. **An app worker is a thread in the gateway process.** App workers are
   `rt-worker` threads in the same process, so `cells.open()` in the console
   reaches the same process-wide registry as the gateway and the other apps.
   Opening a cell another app already opened returns the same inner cell; it
   does not block. This is why the console can be a normal app.
2. **Opening is shared; committing is global.** `CellInner.state.pending` is
   shared. A `put` buffers into that pending set, and **whoever calls `commit`
   commits everybody's pending writes**. A raw write to a cell an app has open
   can commit the app's half-finished work, and the app's next commit can commit
   the console's edit. Therefore: **read-only by default, raw writes only when
   the console is the sole opener** (or for a scratch cell it created).
3. **Cross-process is invisible.** A dir-backed cell holds
   `flock(LOCK_EX|LOCK_NB)` on `cells/<class>/<id>/LOCK` for the life of its
   handles. A second *process* gets `WouldBlock: cell directory is locked by pid
   N`; even read-only inspection is impossible. The console shows the pid from
   `LOCK` and refuses to open.
4. **A cell admin is root-equivalent.** `auth/main` contains password hashes,
   TOTP seeds and sessions; `cloud/main` is the authority for hosts and access.
   Reading either is account takeover. The role model therefore separates
   *managing cells* (`@cells:admin`) from *reading secrets*
   (`@cells:sensitive`, plus role `admin`).
5. **The runtime gained four things in R2** so the console can be safe: cell
   statistics without opening, an exclusive open, a paged `scanPage`, and a
   native read-only SQL query with a row cap. Until a node has that binary, the
   app feature-detects and falls back.
6. **`scan` and `query` are unbounded.** `cell.scan(prefix)` returns every row
   in the prefix; `cell.query` has no limit. A KV browser must narrow the prefix
   and cap the result, and a SQL console must append/limit and show
   "truncated". The native fixes are in §11.
7. **`snapshot`, `applySnapshot`, `quarantine` and `evict` are destructive.**
   `snapshot` truncates the replication log, `applySnapshot` replaces all data,
   `quarantine` drops pending/inflight, `evict` closes the cell under every
   runtime. They require `@cells:admin`, a typed confirmation and an audit row.

## 4. Roles

The app declares four capability tags. Entry needs one of the first three;
the fourth is checked per cell.

```json
{
  "kind": "app",
  "name": "cells",
  "spec": {
    "tags": ["@cells"],
    "hosts": { "@pr": ["cells.example.com"] },
    "entry": "index.js",
    "zone": "example.com",
    "cert": "auto",
    "dns": "address",
    "enabled": true,
    "access": {
      "public": false,
      "grants": [
        { "tag": "@cells:viewer", "label": "Cells viewer", "description": "Inventory, metadata and schemas" },
        { "tag": "@cells:operator", "label": "Cells operator", "description": "Read values, query, export, watch" },
        { "tag": "@cells:admin", "label": "Cells admin", "description": "Mutate, snapshot, quarantine, evict, import" },
        { "tag": "@cells:sensitive", "label": "Cells sensitive", "description": "Read auth/cloud values and exports" }
      ],
      "require": { "any": ["@cells:viewer", "@cells:operator", "@cells:admin"], "all": [] }
    }
  }
}
```

| Action | viewer | operator | admin | sensitive | role `admin` |
| --- | --- | --- | --- | --- | --- |
| inventory, metadata | yes | yes | yes | yes | yes |
| key names, schema (non-sensitive cells) | yes | yes | yes | yes | yes |
| values, rows, read-only SQL, watch | — | yes | yes | yes | yes |
| key names, schema, values, exports of sensitive cells | — | — | — | yes | yes |
| export segment / snapshot (non-sensitive) | — | yes | yes | yes | yes |
| raw KV write (unmanaged cell, exclusive open) | — | — | yes | yes | yes |
| SQL write via `batch` (unmanaged cell, exclusive open) | — | — | yes | yes | yes |
| snapshot, quarantine, evict, apply/import | — | — | yes | yes | yes |
| destroy (trash), restore | — | — | yes | yes | yes |
| audit log (sensitive key names and SQL text) | — | yes | yes | yes | yes |

- `role === "admin"` is `*`; it bypasses the table. Keep those accounts few.
- `@cells:admin` without `@cells:sensitive` can manage `auth/main` (snapshot,
  export metadata) but **cannot read its key names, values or export bytes**.
  Metadata (engine, seq, size, owner) stays visible.
- `@cells:operator` is enough for the audit log; a viewer sees an empty audit
  tab and a notice, not the rows.
- There is no hierarchy: `@cells:operator` does not imply `@cells:viewer` in the
  graph. The app derives `viewer | operator | admin` by checking the tags in
  order, so an operator sees everything a viewer sees.

### 4.1 Managed cells

A managed cell is owned by a live runtime with in-memory state. Raw writes are
disabled; the console links to the proper API.

| Cell | Owner | Use instead |
| --- | --- | --- |
| `apps/routes` | gateway `openApps` | `/_deploy`, `apps.push/remove/rollback` |
| `cloud/main` | gateway `createStore` | `/_cloud` (`record`, `graph`, `apply`) |
| `auth/main` | auth app `create_store` | auth admin API |
| `store/main` (future) | store app | store HTTP API |

Everything else is inspectable; writes require exclusivity (§9.2).

## 5. Architecture

```
browser (SPA)
  │  HTTPS + session cookie
  ▼
gateway on node-a ── h2/h3 ──▶ `cells` app worker (same process)
                               ├── gate()  ──▶ auth.example.com /api/session
                               ├── fs scan $JSREX_STATE_DIR/cells/*
                               ├── cells.open()  (shared in-process registry)
                               ├── cells/audit   (SQL cell, owned by this app)
                               └── SSE: cell.watch(prefix) ──▶ one stream
```

- One app bundle (`apps/cells/`), one host, one worker.
- No separate daemon: it could not open flocked cells.
- No gateway route: the app worker already shares the registry; it cannot call
  `apps.push/remove` (that is the gateway's in-memory route table), and it does
  not need to. Deploy control stays `/_deploy`.
- The app owns exactly one cell, `class: cells, id: audit`. No other app opens
  it, so its writes and commits are safe.

## 6. Inventory

The first release cannot ask the runtime for a cell list, so it reads the
filesystem:

```
$JSREX_STATE_DIR/cells/<class>/<id>/
  LOCK              pid of the holding process (text)
  cell.redb         KV engine
  cell.sqlite[-wal|-shm]  SQL engine
```

Steps:

1. Resolve the state dir: `JSREX_STATE_DIR` → `XDG_STATE_HOME/jsrex` →
   `~/.local/state/jsrex`.
2. `readDir(cells)` → class dirs; `readDir(cells/<class>)` → id dirs.
3. Decode the directory component back to a class/id. The encoder keeps
   `[A-Za-z0-9-]` and escapes every other byte as `_` + two lowercase hex;
   empty becomes `_`. The decode is deterministic (`_` alone is the empty
   string, a literal underscore is `_5f`). Put it in `server/ids.js` with tests
   that round-trip the encoder's own cases (`../../etc`, `a/b c`, `_`, ``).
4. `stat` the cell dir and its files for size and mtime. `readFile(LOCK)` for
   the pid. A non-numeric or unreadable lock is `unknown`.
5. Do **not** open every cell on the list request. Open on detail only. Opening
   creates the directory if missing (we only call it for decoded existing
   dirs), acquires the flock and allocates a handle.
6. If `open` fails with `WouldBlock`, show `locked by pid N` and keep the
   filesystem metadata. Do not retry.

When `op_cell_list`/`op_cell_stat` land (§11), the same endpoint prefers them
and falls back to the scan. The API shape does not change.

## 7. Cell detail

One route, `#/cells/<class>/<id>?tab=…`, with tabs:

**Overview.** Engine, seq, cv, epoch, owner/lease expiry, quarantine peer seq,
size, path (admin only), open state (`shared`/`exclusive`/`locked by pid`),
last modified. Action strip: export segment, export snapshot, refresh.

**KV editor.** Split-pane tree and editor. The tree splits keys on `:` and
`/`; selecting a leaf opens the value in an editor that auto-detects JSON,
text, or binary (binary is hex and read-only). Save (`⌘S` or the button),
Format JSON, Rename (one exclusive commit moves the value), Delete (type the
key), Download (raw bytes), Upload (≤ 512 KiB). Writes follow the exclusive-open
rule; a shared cell is editable through the snapshot rewrite below, and a
managed cell stays read-only. Key names are visible to viewers, values need
operator+. The scan is capped at 5 000 keys and says so; narrow the prefix to
browse the rest. This is the only KV surface — the old flat Keys tab was
removed.

**App links.** A cell whose class normalizes to a deployed host's first label
(`billing` ↔ `billing.example.com`, `auth` ↔ `auth.example.com`) shows an **App**
button in its header; every app shows its matching cells, and `/apps` lists
them per host. Normalization only strips case and non-alphanumerics: there is
no separate mapping table to drift.

**SQL.** Schema sidebar (tables → columns/indexes from `sqlite_master` and
`PRAGMA table_info`), table preview (`LIMIT 100` added by the server), and a
query editor. `_jsrex_*` tables and any statement that touches them are hidden
and denied; the authorizer already rejects them, and the schema list filters
them so the UI never offers a dead click. The editor is read-only by default. Results paginate at 100 rows
and say `truncated` when the native result hit the cap. A separate **Write**
toggle (admin, unmanaged cell only) submits a single statement through
`cell.batch`, so the write enters the changeset log and replicates. The server
never sends writes through `cell.query`.

**Live.** Prefix watch, start/pause/clear, one delta per line
(`seq`, `cv`, added/updated/removed counts, first keys). The stream is an SSE
response fed by `cell.watch(prefix, { signal })`; disconnecting aborts the
signal and releases the watch. Sensitive cells are not watchable without
`@cells:sensitive`.

**Replication.** Export segment (`fromSeq`) as a binary download; export
snapshot; apply an uploaded segment; apply a snapshot; quarantine; snapshot.
Every mutation here is admin + typed confirmation.

**Danger.** Evict, close, release lease, destroy-to-trash (R5), restore (R5).
Each row explains what breaks: `evict` closes the cell under every runtime;
`close` only drops this console's handle; `release lease` fences the current
owner; `snapshot` truncates the replication log.

**Audit.** Per-cell slice of the global audit log.

## 8. HTTP API

All `/api/*` routes are gated and return `cache-control: no-store`. The HTML
shell is also gated, so an anonymous request never sees the SPA.

```
GET    /api/me                         {user, role, tags, perms, sensitiveCells}
GET    /api/overview                   counts, bytes, engines, alerts
GET    /api/cells?q=&engine=&status=   inventory
GET    /api/cells/:class/:id           detail + capabilities
GET    /api/cells/:class/:id/keys?prefix=&cursor=&limit=
GET    /api/cells/:class/:id/key?key=  value (operator+; masked if sensitive)
PUT    /api/cells/:class/:id/key       raw put (admin, unmanaged)
DELETE /api/cells/:class/:id/key       raw delete (admin, unmanaged)
GET    /api/cells/:class/:id/sql/schema
POST   /api/cells/:class/:id/sql/query read-only
POST   /api/cells/:class/:id/sql/write one statement via batch (admin, unmanaged)
GET    /api/cells/:class/:id/watch?prefix=   SSE deltas
POST   /api/cells/:class/:id/export    segment or snapshot download
POST   /api/cells/:class/:id/apply     import segment/snapshot (admin)
POST   /api/cells/:class/:id/snapshot  compact (admin)
POST   /api/cells/:class/:id/quarantine (admin)
POST   /api/cells/:class/:id/evict     (admin)
GET    /api/audit?cell=&actor=&action=&before=
GET    /api/health                     process + inventory summary (gated)
```

Status codes: `200`, `204`, `400` (bad key/prefix/range), `401` (no session),
`403` (denied or missing grant), `404` (unknown cell/key), `409` (shared cell
write without exclusivity), `413` (value/import too large), `422` (invalid
class/id/SQL), `429` (rate limit), `507` (no space).

The server returns capabilities per cell (`canRead`, `canWrite`,
`canExport`, `canWatch`, `managed`, `shared`) so the UI never has to guess.

## 9. Safety model

### 9.1 Read-only default

- `GET` never commits. `get`, `scan`, `query`, `watch`, `owner`, `quarantined`,
  `export` are non-committing.
- `export` reads the log; it does not truncate it. `snapshot` does.
- Values are masked for viewers and for sensitive cells without
  `@cells:sensitive`.
- Every value reveal of a sensitive cell writes an audit row before the bytes
  leave the server.

### 9.2 Raw writes need exclusivity

A raw KV/SQL write is allowed only when **all** hold:

1. the caller is `@cells:admin` (or role admin);
2. the cell is not in the managed table (§4.1);
3. the console holds an **exclusive** open (`cells.open({ exclusive: true })`),
   or the cell is a scratch cell created by the console.

`exclusive` fails with `WouldBlock` / `already open` when any other runtime in
the process has a handle (R2 native). The server maps that to `409 shared-cell`
and offers **export → edit a copy → apply**; it never commits into another
runtime's pending set. Scratch cells are just unmanaged cells and follow the
same rule.

SQL writes always use `cell.batch`, never `cell.query`. `query` executes
arbitrary SQL without changeset capture and would silently break replication.

**Shared rewrite (R7).** A cell that another handle holds is still editable by
an admin. The console exports a snapshot, applies the edit to a memory clone,
and calls `replaceSnapshot(bytes, expectedSeq)`: the native op compares the
committed seq under the commit lock, so a commit that landed meanwhile is
refused with `409 rewrite-race` instead of being overwritten. The owner's
uncommitted writes are dropped, the replay log is truncated to the new floor,
and the lease survives. Managed cells never take this path; destroy/managed
rules still apply.

### 9.3 Destructive actions

- Typed confirmation: the operator types the cell id. No "OK".
- A one-line consequence statement, specific to the action.
- Audit row written **before** the action (intent) and again with the result.
  If the intent audit cannot be written, the action is refused.
- `evict` and `destroy` are hidden behind the Danger tab and are unavailable
  for managed cells. `destroy` moves the directory to
  `cells/.trash/<millis>-<nanos>/cell`; purging deletes it permanently (R5),
  by token, before a cutoff, or all.
- `applySnapshot` and `apply` require the cell to be exclusive; the server
  refuses on a shared cell.

### 9.4 Transport and browser

- Same-origin only; no CORS headers.
- Mutations require `content-type: application/json`, an `Origin` matching the
  host, and `sec-fetch-site: same-origin` when present. No form posts.
- `cache-control: no-store`, `x-content-type-options: nosniff`,
  `x-frame-options: DENY`, `referrer-policy: no-referrer`, and a CSP with
  `default-src 'self'; connect-src 'self'; frame-ancestors 'none'`.
- No values, keys of sensitive cells, or tokens in the journal. Audit stores a
  SHA-256 prefix for sensitive keys, never the key.

## 10. UI

A client-rendered SPA, the same shape as `security` and `auth`: `index.html`
loads `app.jsx`, `mount()` renders one tree inside an `effect()`, module-scope
signals hold `user`, `cells`, `selected`, `tab`, `busy`, `error`. No hydration.

**Shell** (copy `apps/security/public/views/shell.jsx`):

```
header: brand · "cells" · environment · connection pill · user chip
nav:    Overview · Cells · Replication · Search · Audit · Trash · Access
main:   banner (role / warnings) · current view
```

**Pages**

| Page | Contents |
| --- | --- |
| Overview | stat cards; cell map grouped by class (tile per cell, sized list with a List toggle); recent audit |
| Cells | search, engine/status/class filters, sortable table, pagination |
| Cell | tabbed detail (§7) |
| Apps | deployed bundle list, source/asset tree, draft editor, deploy |
| Replication | seq/cv/epoch, lease owner, quarantine/poison, open handles, CSV |
| Search | bounded cell/key search with per-cell caps and warnings |
| Trash | retention purge, per-entry purge, restore |
| Audit | filterable table + detail drawer |
| Access | what each tag can do, sensitive cells, managed cells, "root-equivalent" notice |

**Components to reuse** (`_shared/client/ui.jsx`): `Card`, `Button`,
`IconButton`, `Icon`, `Field`, `Input`, `Textarea`, `Select`, `Badge`,
`Readout`, `Empty`, `Overlay`, `Panel`, `DialogHeader`, `Toolbar`. Plus
`_shared/client/http.js` for the request helpers and `_shared/client/assets.js`
for JSX/Tailwind serving.

**Components to build**

- `DataTable` — sort, page, row selection, sticky header.
- `StatusDot` — `healthy | shared | locked | quarantined | poisoned | evicted`.
- `KeyTree` — key-prefix tree; `:`/`/` segments, counts, filter, cap banner.
- `FileEditor` — JSON/text/binary value, pretty-print, save, rename, delete,
  download, upload, dirty guard.
- `SqlConsole` — schema tree, editor, result grid, `truncated` banner, write toggle.
- `DeltaTail` — SSE lines, pause, clear, reconnect with backoff.
- `TypedConfirm` — input must equal the cell id; consequence text; danger tone.
- `MaskedValue` — lock, "reveal" (audited), and the required grant.
- `RoleBadge` — viewer/operator/admin/sensitive, with the effective source.

**Tailwind.** `public/tailwind.input.css` imports Tailwind and sources both
`./` and `../_shared/client`; the compiled `public/tailwind.css` is checked in,
as in `security` and `headscale`. No runtime build.

**Deep links.** Path-based routes (`/cells/auth/main?tab=keys`) with an SPA
fallback in the app handler: `/api/*` is JSON, everything else is `index.html`.
This makes tabs linkable and survives a refresh.

## 11. Runtime work

Ordered by what the console cannot be safe without.

| # | Addition | Shape | Why |
| --- | --- | --- | --- |
| 1 | Read-only SQL query (shipped) | `cell.query(sql, params, { readOnly: true, limit })` → `{columns, rows, truncated}` | `query_only` in native code; `query` must never execute a write |
| 2 | Paged scan (shipped) | `cell.scanPage(prefix, after, limit)` → `{rows, next}` | a KV cell can have millions of keys; `scan` returns them all |
| 3 | Cell stat + exclusive open (shipped) | `op_cell_stat(class, id)` → `{engine, seq, cv, epoch, owner, openHandles, size, lockedBy, quarantined, poisoned}`; `cells.open({ exclusive: true })` → `WouldBlock`/`already open` if shared | exclusivity check, lock pid, no open side-effect |
| 4 | Cell list | `op_cell_list()` → `stat[]` | inventory without a directory walk |
| 5 | SQL row cap (shipped) | `limit` on the query reply, stopped natively | native must stop reading, not JS after the fact |
| 6 | Destroy/restore (shipped) | `op_cell_destroy(class,id)` → trash token; `op_cell_restore(token)` | safe deletion with undo |
| 7 | Commit history (shipped) | `op_cell_history(handle, from, limit)` | persisted log history, not the in-memory watch buffer |

Items 1, 2, 3, 5, 6 and 7 shipped in R2/R3. Item 4 (a native `op_cell_list`)
remains. The JS read-only guard stays as a second layer; native `query_only` is
the boundary. The app feature-detects every new op, so an older binary falls
back or reports `501 runtime-feature`.

## 12. Project layout

```
apps/cells/
  index.js                     export const fetch
  dev.js                       127.0.0.1:8101 with a fake admin gate
  app.cells.json               app record for `cloud put`
  server/app.js                gate, headers, assets, SPA fallback
  server/config.js             access, limits, managed/sensitive map
  server/ids.js                encode/decode cell dir components
  server/inventory.js          fs scan, lock pid, state-dir discovery
  server/cells.js              open, capabilities, KV/SQL, export, lifecycle
  server/audit.js              cells/audit schema, append, query
  server/routes.js             `/api/*` dispatch and SSE
  public/index.html
  public/app.jsx               mount + view switch
  public/state.js              signals, boot, router, loaders
  public/api.js                request helpers
  public/confirm.jsx           typed confirmation
  public/views/{shell,overview,cells,cell,audit,access}.jsx
  public/views/cell/{overview,keys,sql,live,replication,danger,audit}.jsx
  public/ui.jsx                DataTable, Status, Notice, JsonBlock, …
  public/tailwind.input.css
  public/tailwind.css          compiled, checked in
  tests/core.test.js           ids, SQL fence, capability matrix
```

R1 is implemented. `server/cells.js` carries the KV, SQL, replication and
lifecycle calls; `server/routes.js` owns the SSE stream. Views are split by tab
for the house file cap, not for architecture.

Keep every file inside the house cap (~150 lines, hard 400). Views are split by
tab for that reason, not for architecture.

## 13. Increments to `example.com`

Each increment is a separate bundle deploy (`jsrex cloud deploy --only cells`).
Increments marked **runtime** also need a binary release; the app must
feature-detect the new op and keep working on the old binary.

| Release | Scope | Deploy | Gate |
| --- | --- | --- | --- |
| **R1 — inventory + read** | gate, `cells.example.com`, fs inventory, cell detail, KV read/write (scratch), SQL schema + read-only query, SSE live, export, snapshot/quarantine/evict, audit | app only | auth matrix; locked cell shows pid; viewer sees no values; operator does; every mutation/reveal audited |
| **R2 — native safety (shipped)** | `op_cell_stat`, exclusive open, paged `scanPage`, read-only SQL + row cap; app prefers them | runtime + app | exclusive open refuses a shared cell; `INSERT` in the read-only console is rejected; a 1M-key scan pages |
| **R3 — operate (shipped)** | persisted history, apply segment/snapshot, destroy-to-trash and restore, typed confirmations | runtime + app | history pages newest-first; apply round-trips a scratch cell; destroy refuses live handles/foreign locks; restore returns the cell |
| **R4 — daily driver (shipped)** | audit paging + CSV/JSON, global cell/key search, saved queries (localStorage), CSV/JSON export of keys and results, `⌘K` palette, `/`, `?`, `Esc` | app only | search is bounded (24 cells, 2 000 keys/cell, 20 hits/cell, 200 total) and honours per-cell `canList`; a save/load round-trip survives reload |
| **R5 — lifecycle (shipped)** | native `op_cell_list`, `op_cell_purge` (token/retention/all), streaming apply via `appendFile` + `op_cell_apply_path`, replication dashboard | runtime + app | list never opens a cell; purge is typed-confirmed and audited; a chunked apply over 8 MiB streams to a spool file and is applied from disk |
| **R6 — files (shipped)** | key tree + editor: create, edit, format, rename, delete, download, upload, dirty guard, `⌘S` | app only | rename is one commit; a capped scan is visible |
| **R7 — sources + shared edits (shipped)** | deployed-bundle browser/editor at `/apps` (source, assets, versions, local drafts), app↔cell cross-links, `op_cell_replace_snapshot` and admin rewrite of shared cells | runtime + app | an app bundle is browsable per version with escape paths rejected; a shared edit is a seq-compared snapshot swap and a concurrent commit is refused |
| **R8 — deploy from the console (shipped)** | `POST /api/apps/:host/deploy` packs the selected version plus browser drafts, signs a 15-second host-scoped token with the console's own deploy key and posts it to `/_deploy`; `/api/me` reports `deploy.ready` | app only (+ one-time key install) | an operator cannot deploy; a cross-origin admin cannot; republishing a deployed version with no drafts returns the identical version hash |

R1 is deliberately useful on its own. R2 makes raw editing honest: an
unmanaged cell can be written only while the console holds the exclusive open,
and a shared cell returns `409` instead of committing into another runtime's
pending set. R4 makes it a daily driver without new native surface. R5 makes it
survivable: inventory is one native call, trash has a permanent-purge path, and
a large apply no longer has to fit in a request buffer. Blob replication (the
`docs/data/store.md` phase) is the remaining slice.

**R8 — the deploy bridge.** The console never holds the root deploy key and never
puts a token in the browser. It owns a second Ed25519 key whose public half is in
the deploy key set the gateway reads at boot; the private half lives at
`/srv/jsrex/cells-deploy-key.json` (www-data, 0600). On deploy the server
re-reads the deployed tree from disk, applies the drafts, takes `entry` from the
`apps/routes` record, packs the bundle, signs `scope: [host]` for 15 seconds and
posts to `/_deploy` server-side. The token therefore outlives no page load and
cannot reach any other host. Republishing an unchanged version is byte-identical,
which is what makes "deterministic, so edit it" true for apps as well as cells.

## 14. First deploy runbook

Order matters: the app must be deployed **after** `apply --gate`. If the host is
not in `access:hosts`, the gate resolves `404` and falls back to a hostless
session check, which admits any signed-in member.

```sh
# 1. record (validate, then write)
jsrex cloud put app/cells --file app.cells.json --dry-run
jsrex cloud put app/cells --file app.cells.json

# 2. grants + host gate
jsrex cloud apply --gate --dry-run
jsrex cloud apply --gate

# 3. certificate: only if explain shows a new SAN (the wildcard may cover it)
jsrex cloud explain cells.example.com
jsrex cloud apply --certs

# 4. bundle
jsrex cloud deploy --only cells --dry-run
jsrex cloud deploy --only cells
```

Then assign tags in the auth admin (Users → Edit tags): `@cells:viewer`,
`@cells:operator`, `@cells:admin` as needed; `@cells:sensitive` only where the
person must read `auth/main` or `cloud/main`.

Verification, in order:

```sh
curl -s -o /dev/null -w '%{http_code}\n' https://cells.example.com/            # 302/401
curl -s -o /dev/null -w '%{http_code}\n' https://cells.example.com/api/cells   # 401
# with a session cookie: /
curl -s -b cookie.txt https://cells.example.com/api/me | jq .perms             # viewer/operator/admin
curl -s -b cookie.txt https://cells.example.com/api/cells | jq 'length'
```

The auth matrix is the acceptance test: anonymous `401`; member without a
`@cells:*` tag `403`; viewer `200` with values masked; operator `200` with
values; admin `200` with capabilities; a sensitive cell masked for admin
without `@cells:sensitive`.

Rollback: redeploy the previous bundle. Remove the host with
`jsrex deploy --remove cells.example.com --to https://example.com` (or
`DELETE /_deploy?host=cells.example.com`); the host then falls back to `example.com`.
Never run a bare `cloud deploy` while releasing this app.

## 15. Operations

- **Audit cell.** `cells/audit` is SQL, owned by this app, migrated on boot.
  Columns: `id`, `at`, `actor`, `action`, `cell`, `detail`, `ok`. Rows older
  than 180 days are deleted by a sweep. Every mutation, export, reveal and
  destructive intent is one row. No values, no sensitive keys.
- **The console is not a metrics endpoint.** `/api/health` is gated. Liveness
  stays `https://example.com/_health`. The gateway journal already prints the
  heartbeat; the console adds no scraper.
- **Backups.** The console is stateless except `cells/audit`; back that cell up
  with the rest. Do not back up `.trash` automatically.
- **Rate limits.** Reuse `createDeployGuard` for `/api/*` mutations keyed by
  user + cell; reads are bounded by page size, not by a token bucket.
- **No long-running work in the request.** Export/import stream or are capped;
  a large export is a download, not a buffered JSON response.
- **Memory.** The inventory is filesystem metadata only. Never open a list of
  cells to build the list. The KV browser caps a scan at 5 000 rows and says so.

## 16. Non-goals

- A deploy console for routes, certs and DNS. Those stay `/_deploy` and
  `/_cloud`; the console shows `apps/routes` read-only, links out, and only
  republishes existing app hosts from their own deployed sources plus drafts.
  It never creates a route, a cert or an app record.
- A secret manager. `rt:secrets` is not a cell; the console does not read
  `secrets.json`.
- A general SQL IDE. Read-only by default, one statement at a time, no
  transactions across requests, no `ATTACH`.
- Multi-node cell browsing. A cell is owned by one process; the console sees
  this node. The Replication page shows this node's counters and leases; it
  never opens a remote cell, and peer transport stays per-cell in the app that
  owns it.
- Editing managed cells. There is no "I know what I'm doing" override for
  `auth/main`, `cloud/main`, `apps/routes` or `store/main`.
- A public or unauthenticated mode. There is exactly one host and it is gated.

## 17. Open questions

1. **Host.** `cells.example.com` is the working name. A path under `admin.example.com`
   would centralize admin surfaces, but the gate and the app record are simpler
   with a dedicated host.
2. **Sensitive policy.** Is `@cells:sensitive` the right boundary, or should
   reading `auth/main` require role `admin` only? The draft uses a tag so it can
   be delegated without minting another role.
3. **Raw edits at all.** Answered by R2: exclusive open makes an ad-hoc cell
   safe, and a shared cell is refused with `409`.
4. **History.** `export` gives segments, not a human commit log. Is
   `op_cell_history` worth the new op, or is the export viewer enough?
5. **Trash retention.** 7 days, 30 days, or until the next successful backup?
6. **Search.** Global key search across every KV cell is O(all keys). R4 bounds
   it to the first 24 KV cells, 2 000 keys per cell, 20 hits per cell and 200
   hits total, reports `truncated`, and skips cells whose `canList` is false. A
   native index would be a different feature (R5+).

## 18. Decisions this draft makes

- A normal gated app on `cells.example.com`, in-process cell access, no daemon and
  no gateway route.
- Read-only by default; a shared `commit` is treated as radioactive.
- Managed cells are read-only and link to their owning API.
- Four grants, with `@cells:sensitive` separate from `@cells:admin`.
- SQL reads use a native read-only query (R2) and SQL writes use `batch`.
- Danger is a tab with typed confirmation, an intent audit row and a trash.
- R1 ships without runtime changes; R2 makes editing safe; R5 adds lifecycle.
