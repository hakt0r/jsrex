# Object store and CDN (`store`) — design

Status: **v1 implemented** · 2026-10-29 · bucket schema, plan, auth gate,
`apps/store` data path, folder-backed buckets (`movies`), upload/delete UI
and `jsrex store` CLI are live; blob replication, streaming upload and multipart
remain out of scope.

The one-sentence version: **buckets and keys in a durable cell, bytes on disk,
served by jsrex over h2/h3 — private by default, deliberately loud when public,
browsable by anyone who is allowed to read.**

This is not an S3 clone. It is the object plane built on what jsrex already
has: TLS, HTTP/2, HTTP/3, conditional GETs, ranges, immutable cache headers and
zero-copy file responses. The bucket, the key, the listing and a permission
model that defaults to closed are the layer it adds.

The normative record and HTTP rules live in
[`cloud-contracts.md`](../deploy/cloud-contracts.md). This document is the
design, the reasoning and the work split.

## 1. What already exists

Almost every primitive is in the tree. A store must compose them, not invent a
new engine.

| Need | Existing piece | Where |
| --- | --- | --- |
| Durable metadata, commits, replication, leases | `rt:cells` (KV + SQLite cells) | `js/rt/cells.js`, `crates/rt-cells` |
| Content-addressed bodies, TTL, reclaim | `rt:apps/objects` | `js/rt/apps/objects.js` |
| Static file serving, MIME, traversal guard | `rt:apps/static` | `js/rt/apps/static.js` |
| Zero-copy file responses | `file(path)` | `js/rt/net/file.js` (ADR-0002) |
| h2/h3, TLS, SNI, HTTP/1.1 front | `startGateway` | `js/rt/gateway.js` |
| Host records, access, derive/apply | cloud graph | `js/rt/cloud/**`, `docs/deploy/cloud-config.md` |
| One authorization implementation | `allowed(user, app)` + `/api/session` | `docs/deploy/cloud-contracts.md` §4 |
| Private-by-default gate | `access.public`, grants, require | `_shared/auth-gate.js` |
| A real artifact workload | published release artifacts | on node disk, manifest browsing |
| A real media workload | published HLS segments | on-demand cache |
| `meta/<hash>` + `blob/<hash>`, drop vs delete | FEMTA | `femta/storage/json.js` |

The important correction to the prior-art note in `docs/internals/prior-art.md`: jsrex's
`rt:apps/objects` **does** deduplicate bodies by SHA-256. FEMTA did not. That
makes content addressing a safe foundation rather than a label.

## 2. What the design had to add

The v1 implementation closes the gaps below; they are kept as the rationale for
the layout, not as an open task list.

1. **A bucket.** Objects today are route-addressed (`host + method + path`) and
   live in the app table. There is no named namespace with its own listing.
2. **A big-store layout.** `openObjects` loads every object record into memory
   on open and `scan(prefix)` has no cursor or limit. It is a route table
   (10 000 records), not a million-key store.
3. **Bucket-level access.** The gate is per host. Many buckets share one store
   host, so the host cannot decide.
4. **A browser.** Listing exists only as artifact manifests or directory
   listings bolted onto `staticHandler`.
5. **Cache and range semantics.** `staticHandler` sets a content type and
   nothing else: no ETag, no `If-None-Match`, no `Range`, no `Cache-Control`,
   and `HEAD` reports `content-length: 0` on this runtime today.
6. **A write surface.** Deploy tokens authorize a host, not a bucket.

## 3. Model

| Term | Meaning |
| --- | --- |
| **bucket** | A named namespace. A `bucket` record in `cloud/main`; the name is the record name. |
| **object** | A `(bucket, key)` row in the store cell. |
| **blob** | Immutable bytes, addressed by SHA-256. One blob may back many objects. |
| **ETag** | The quoted SHA-256 of the bytes: `"<64 hex>"`. Strong, stable, content-addressed. |
| **version** | The ETag in the URL: `?v=<etag>`. The immutable URL a CDN can cache forever. |

Keys are opaque UTF-8, per S3: up to 1024 bytes, no NUL, slashes are ordinary
characters and are **not** normalized. A key never becomes a filesystem path;
the only path derived from content is the blob hash.

URLs are path-style:

```
https://storage.example.com/<bucket>/<key>        # source (authoritative)
https://<cache-host>/<bucket>/<key>           # optional bounded read-through cache
https://storage.example.com/<bucket>/<key>?v=<etag>
https://storage.example.com/<bucket>/?format=json
```

**Canonical source and caches.** `spec.host` is the primary serving host.
`spec.source` is optional and names the authoritative host, defaulting to
`host`; when both are present they MUST differ. `spec.hosts` optionally lists
every serving host. The source host is authoritative and cloud-replicated;
every other host in `hosts` is a bounded read-through cache. Caches are
read-only (GET/HEAD/list), bounded by `spec.cache.{maxBytes,maxObjects,ttl}`,
and evict oldest entries. In v1 they fetch bytes from the source on a miss; the
blobs themselves are not replicated (§4).

Virtual-host buckets (`<bucket>.storage.example.com`) need wildcard DNS, a wildcard
certificate and a bucket-to-host map. They are not in v1; path-style keeps that
door open because bucket names follow the DNS-compatible rule.

## 4. Where the bytes live

One store cell, `class: store`, `id: main`, **SQLite engine**. Buckets are rows,
not cells. A cell per bucket would need a cell destroy operation that does not
exist, and it would make cross-bucket dedup impossible. If one cell ever becomes
the limit, shard by bucket prefix into `store/<shard>`.

```sql
CREATE TABLE usage (
  bucket TEXT PRIMARY KEY,
  bytes  INTEGER NOT NULL,
  objects INTEGER NOT NULL
);

CREATE TABLE objects (
  bucket   TEXT NOT NULL,
  key      TEXT NOT NULL,
  etag     TEXT NOT NULL,
  size     INTEGER NOT NULL,
  type     TEXT NOT NULL,
  encoding TEXT NOT NULL DEFAULT '',
  created  INTEGER NOT NULL,
  modified INTEGER NOT NULL,
  meta     TEXT NOT NULL DEFAULT '{}',
  body     BLOB,
  PRIMARY KEY (bucket, key)
);

CREATE INDEX objects_by_etag ON objects (etag);

CREATE TABLE blobs (
  etag    TEXT PRIMARY KEY,
  size    INTEGER NOT NULL,
  refs    INTEGER NOT NULL,
  created INTEGER NOT NULL
);
```

- `body` is non-null for objects at or below `inlineBytes` (default 64 KiB).
  Small objects commit atomically with their metadata and replicate with the
  cell log.
- Above the threshold `body` is null and the bytes live at
  `<root>/blobs/<etag>`. `blobs.refs` counts objects that point at it.
- The blob file is written to `<root>/incoming/<random>` first, hashed while it
  streams, then `rename(2)`d to `blobs/<etag>` **before** the SQL commit. A
  committed row therefore never points at a missing blob. A blob written but
  not committed is an orphan, swept after `orphanTtl`.
- Deletion commits the row removal and the refcount decrement; the unlink
  happens after commit. A crash between the two leaves a zero-ref blob, which
  the same sweep collects.
- `usage` is updated in the same transaction, so quotas are O(1), not a
  `SUM(size)` over the bucket.

Why not `openObjects`: its in-memory `records` map and whole-prefix scans are
right for a route table and wrong for a store. Reuse its ideas — SHA-256 bodies,
refcounts, reclaim — not its implementation.

**Replication.** The cell log replicates metadata and inline bodies. Spilled
blobs do not replicate through `rt:cells`; a peer that receives a segment must
fetch missing blobs by hash. That is a separate blob replicator (phase 5). V1 is
honest about being a single-node origin.

## 5. Access

A bucket is a graph record, because access is intent and the graph is the
authority. It reuses the app access shape exactly:

```json
{
  "kind": "bucket",
  "name": "releases",
  "spec": {
    "host": "storage.example.com",
    "hosts": ["storage.example.com"],
    "enabled": true,
    "immutable": true,
    "list": true,
    "maxBytes": 0,
    "maxObjects": 0,
    "ttl": 0,
    "cache": { "maxBytes": 0, "maxObjects": 0, "ttl": 0 },
    "access": {
      "public": false,
      "grants": [{ "tag": "@releases:reader", "label": "Releases reader" }],
      "require": { "any": ["@releases:reader"], "all": [] }
    }
  }
}
```

| field | default | rule |
| --- | --- | --- |
| `host` | — | required FQDN; primary serving host; must be declared by an enabled app |
| `source` | `host` | optional FQDN; authoritative host; MUST differ from `host` |
| `hosts` | `[host, source]` | optional FQDN[]; every serving host; MUST include `host` and `source`, and MUST be unique |
| `enabled` | `true` | `false` removes it from the derived table; data stays |
| `immutable` | `true` | `?v=<etag>` URLs get the year-long cache header |
| `list` | `true` | listing is allowed only when `public: true` (inside the authenticated host) |
| `maxBytes` / `maxObjects` | `0` | `0` means unlimited; checked before commit |
| `ttl` | `0` | seconds; `0` means never expires |
| `cache` | `{maxBytes:0,maxObjects:0,ttl:0}` | bounds for every non-source read-through cache host; `0` means unbounded |
| `root` | — | optional absolute directory; when set the bucket is read-only and filesystem-backed (top-level files only in v1) |
| `access` | `{public:false,grants:[],require:{any:[],all:[]}}` | identical to `app.access` |

A bucket may point at a directory instead of the cell:

```json
{
  "kind": "bucket",
  "name": "movies",
  "spec": {
    "host": "storage.example.com",
    "root": "/storage/Movies",
    "immutable": true,
    "access": { "public": false, "require": { "any": ["@movies:reader"] } }
  }
}
```

A `root` bucket is read-only: GET/HEAD/list and ranges come from disk, and
PUT/DELETE return `403`. Keys are top-level file names in v1; nested directories
are not walked.

All bucket hosts (`host`, `source`, `hosts`) MUST be declared by an enabled app,
and every host of one bucket MUST belong to the same app. That is the graph
check; the serving host does not get to decide a bucket's access on its own.

The safe default is the absence of a declaration. A bucket is created private,
with no grants and an empty `require` (any signed-in member). Making it public
is a separate, explicit control-plane act (§5.2).

`allowed(user, bucket)` is the same function as `allowed(user, app)`:

```
allowed(user, bucket) =
  bucket.access.public == true
  or ('*' ∈ effective(user))
  or (
      every tag in require.all ∈ effective(user)
      and (require.any is empty or some tag in require.any ∈ effective(user))
  )
```

To keep one implementation, the compiler emits `access:buckets` next to
`access:hosts`, and the auth service resolves it:

```
GET /api/session?bucket=<name>
  401  no session / disabled account
  403  signed in, missing a grant
  200  { user, bucket, allowed: true, public, require, effective }
  404  unknown bucket
```

and one bulk read for the browse root:

```
GET /api/buckets
  200  [{ bucket, host, source, hosts, public, list, immutable, maxBytes,
           maxObjects, ttl, cache, require }]
```

The store maps `200 → serve`, `401 → login/401`, `403 → deny/403`, exactly like
`_shared/auth-gate.js`.

### 5.1 The store hosts are auth-gated

The user deliberately wants `storage.example.com` (and any configured cache host)
behind the auth gate, even though a bucket may be `public`. The host gate and
the bucket gate both apply: a request must first pass the app's host gate, then
the bucket's `access` decision before a key is touched. `nodes.example.com` is not a
store host; it is the node admin frontend.

This is a deviation from the earlier "public store host" reasoning in this
draft. That design made `public` an anonymous-access switch by leaving the host
open so a public bucket was reachable without a session. The user wants the
store itself behind identity instead. The cost is that a `public` bucket is not
anonymously readable; the benefit is one gate per host and no accidental
anonymous surface when a bucket is flipped.

Inside an authenticated host, `public` only affects cache headers and listing:
a `public` bucket may be cached by a shared cache and listed to any caller who
already passed the host gate. A private bucket gets `private, no-store` and its
listing is restricted. Because the host gate runs first, a public bucket can
still require a session.

Validation does not require the hosting app to be public. It does require every
bucket host to be declared by an enabled app, and all of a bucket's hosts to
belong to one app. Only one app may own the store hosts.

### 5.2 Public is loud and audited

`public: true` means "anyone who passed the host gate may read this, a shared
cache may store it, and it may be listed." That is a deliberate act, not a push
side-effect:

- Only the control plane can flip it. A bundle push MUST NOT change `access`
  (`pinned` already protects a `cloud put` record).
- `jsrex store public <bucket>` refuses without `--yes <bucket>`; the operator
  types the bucket name. `jsrex store private <bucket>` needs no confirmation.
- A public bucket MUST NOT declare grants. Validation rejects it, the same rule
  as `app.access`.
- The flip writes the existing audit record (`updated.by`, `updated.at`) and a
  line in the store log.
- The CLI prints public rows **red**; the browse page renders a red banner; the
  admin Access tab renders the bucket with a red left border and the words
  "PUBLIC — cacheable and listed to any authenticated caller".
- `publicWrite` does not exist. Writes are always authenticated.

Public listing is on by default (`list: true`). `list: false` on a public
bucket means "cacheable and readable by key, no index". It is not a security
boundary and the UI says so.

### 5.3 Writes

Two paths, same verifier:

1. **Session + grant.** `@<bucket>:writer` (or `*`). Used by the browser and
   the admin UI.
2. **Store token.** An Ed25519 JWT signed by the existing deploy key, verified
   with the same public JWK set (`rt:deploy/auth.js`). Scope:
   `bucket:<name>` or `bucket:<name>:read`. `exp` is mandatory. Used by CI.

Presigned reads are the same token in `?st=<jwt>`, with `act: read` and a short
TTL. The URL is a bearer token: log its creation, never its use. For a public
bucket no token is needed.

SigV4 is not implemented. "S3-like" here means the resource model and the HTTP
verbs, not wire compatibility with `aws s3`. A SigV4 adapter can be a separate
front if someone needs the AWS SDK.

## 6. HTTP surface

```
GET    /                                    buckets visible to the caller
GET    /<bucket>/                           browse (HTML) or list (JSON)
GET    /<bucket>?list-type=2&prefix=&delimiter=&continuation-token=&max-keys=
PUT    /<bucket>/<key>                      put object
GET    /<bucket>/<key>                      get object
HEAD   /<bucket>/<key>                      head object
DELETE /<bucket>/<key>                      delete object
DELETE /<bucket>                            delete bucket (empty, or --recursive)
```

Status codes: `200`, `201` (created), `204` (deleted), `206` (partial), `304`
(not modified), `400` (bad key/range), `401` (no session), `403` (denied), `404`
(no bucket/key), `409` (bucket exists), `412` (precondition failed), `413` (too
large), `416` (range not satisfiable), `422` (invalid key or public+grants),
`429` (rate limit), `503` (not initialized).

A 401/403 is returned for a bucket that exists but the caller cannot read; a 404
is returned only when the bucket or key does not exist. Existence is not a
secret from a signed-in caller, and anonymous callers get 401 regardless.

### 6.1 Cache

| Object | Headers |
| --- | --- |
| public bucket, `?v=<etag>` or `immutable` | `Cache-Control: public, max-age=31536000, immutable` |
| public bucket, mutable key | `Cache-Control: public, max-age=300, must-revalidate` |
| private bucket | `Cache-Control: private, no-store` |

Every object response carries `ETag`, `Last-Modified`, `X-Content-Type-Options:
nosniff` and `Accept-Ranges: bytes`. The host gate runs before these headers
matter: `public` describes shared-cache behaviour and listing, not anonymous
reachability (§5.1). `If-None-Match` wins over `If-Modified-Since`
and returns `304` with no body. A private response is never stored by a shared
cache; the browser can still revalidate with its ETag.

### 6.2 Range

Single range in v1, and only for spilled blobs (an inline body is already in
memory and can be sliced):

```
Range: bytes=0-1023
206 Partial Content
Content-Range: bytes 0-1023/123456
```

`If-Range` compares the ETag. Multiple ranges get `200` with the whole object,
not `multipart/byteranges`. This is enough for `<video>` seeking and resumable
downloads.

`file(path)` currently serves a whole file zero-copy. Range needs the same
native handle with an offset and length (`file(path, { offset, length })`), or
the response copies the slice. The copy is acceptable for a first version and
named as such; the zero-copy option is a small `rt:net` extension (phase 2).

### 6.3 Conditional writes

- `If-None-Match: *` on `PUT` is create-only (`412` if the key exists).
- `If-Match: "<etag>"` on `PUT`/`DELETE` is compare-and-swap (`412` otherwise).
- This is the safe overwrite primitive. Without it, two publishers silently
  clobber each other.

### 6.4 Upload path

```
request.body (ReadableStream)
  → hash + count while streaming
  → incoming/<random>           (temp, same filesystem)
  → fsync
  → blobs/<etag>                (rename, atomic)
  → SQL: upsert object, bump refs, update usage
  → commit
  → ETag
```

Validation happens before the first byte is committed: key length, content
length (if declared), quota (`usage` + size), and the conditional header. If the
body exceeds `maxBytes`, the temp file is removed and `413` is returned.

**Gap:** `rt:io.writeFile` accepts bytes, not a stream, and there is no exported
file handle. V1 therefore caps a single PUT at 64 MiB and buffers it, matching
the deploy bundle limit, or waits for a streaming writer. A store that claims to
handle large media needs `op_io_open` + a write loop + `fsync` before this goes
live. This is the first runtime work item, not an afterthought.

Multipart upload is out of scope for v1.

### 6.5 Listing

`GET /<bucket>/?format=json` and `Accept: application/json`:

```json
{
  "bucket": "releases",
  "prefix": "defy/",
  "delimiter": "/",
  "keys": [
    { "key": "defy/1.2.3.zip", "size": 48120394, "etag": "\"…\"", "type": "application/zip", "modified": "…" }
  ],
  "commonPrefixes": ["defy/linux-intel/"],
  "truncated": false,
  "cursor": null
}
```

`list-type=2` uses `prefix`, `delimiter`, `max-keys` (default 1000, max 1000)
and `continuation-token`/`cursor`. The SQL is a range query
(`bucket = ? AND key >= ? AND key < ? ORDER BY key LIMIT ?`), so paging is
`O(page)`, not `O(bucket)`. Common prefixes consume the page exactly like S3:
after emitting `p/`, jump the cursor past `p\uffff` instead of reading every key
under it.

Keys are sorted by UTF-8 byte order (SQLite `BINARY` collation). Full keys are
returned; the browser derives the display name after the last delimiter.

## 7. Browsing everything

`GET /<bucket>/` with `Accept: text/html` renders one page, server-side. The
listing itself needs no client JavaScript; the only script is the shared
`menu.js` that renders the apps / user / role / sign-out menu:

- breadcrumb from the key prefix;
- folders first (common prefixes), then objects;
- columns: name, size, modified, ETag (short), actions (open/download/copy URL);
- search box that submits `?prefix=`;
- paging via cursor links;
- a visibility banner:
  - **private** — a lock and "signed in as … / @release:reader";
  - **public** — a red banner: `PUBLIC — cacheable and listed to any
    authenticated caller`, red left border, red badge on every row group.

The root (`GET /`) lists visible buckets with the same banner rules. There is
no hidden bucket in the UI: if the caller cannot read it, it is not listed; if
it is public, it is listed in red.

The page is plain HTML + a small hand-written stylesheet
(`apps/store/public/store.css`), not a Tailwind build. A listing does not
need a build step, and the repo already has one place where a Tailwind rebuild
is required (`_shared`). The stylesheet is the only project asset that
must be updated when the HTML changes.

## 8. CLI

No new binary. `jsrex store` is a thin client over the HTTP API and `/_cloud`:

```sh
jsrex store ls                          # public buckets in red
jsrex store create releases             # private, no grants
jsrex store put ./dist releases/defy/1.2.3 \
  --type application/zip --token-file ~/.config/jsrex/store.token
jsrex store get releases/defy/1.2.3 -o out.zip
jsrex store rm releases/defy/1.2.3
jsrex store public releases --yes releases
jsrex store private releases
jsrex store token --bucket releases --ttl 900 > ~/.config/jsrex/store.token
jsrex store sign releases/defy/1.2.3 --ttl 300
```

Implemented verbs are `ls`, `buckets`, `put`, `get`, `stat`, `rm`, `url` and
`tree`. The client is cookie-authenticated in v1: pass `--cookie` or
`--cookie-file`; the credential comes from that flag or the secrets store, and
the store URL from `config.json`. A bearer token is forwarded if supplied, for a
future token path. `jsrex store create/public/private/gc` remain design-only
because buckets are graph records, not client-created rows.

`public` prints, in red, the URL that will now be cacheable and listed before
it flips. `private` flips first and prints confirmation. Colour is a signal,
not the only signal: the words `PUBLIC` and the bucket URL are always present.

## 9. Cloud graph changes

The schema, `plan_buckets` and `explain --bucket` parts are landed; the rest
are contract edits made before the code.

1. **New record kind `bucket`** in `docs/deploy/cloud-contracts.md` §1. A sixth kind
   is deliberate, not an extension point.
2. **Validation** (`js/rt/cloud/schema`): DNS-compatible name
   (`^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$`), unique by record key, `host` required
   FQDN, `source` optional and MUST differ from `host`, `hosts` optional and
   MUST include `host` and `source` with no duplicates, every bucket host
   declared by an enabled app and all of a bucket's hosts owned by the same
   app, public + grants rejected, quotas and cache bounds non-negative
   integers.
3. **`plan_buckets(records)`** in `plan_cloud`, alongside `plan_gate`, sorted by
   bucket name:
   `[{ bucket, host, source, hosts, public, list, immutable, maxBytes, maxObjects, ttl, cache: { maxBytes, maxObjects, ttl }, require: { any, all } }]`.
   `plan_gate` now carries `apps`, `catalog`, `access` and `buckets`.
4. **`apply --gate`** posts `{ catalog, access, apps, buckets }`; auth persists
   `catalog:apps` and `access:buckets` next to the host and grant documents.
5. **Auth**: `/api/apps`, `/api/buckets` and `/api/session?bucket=` per §5.
6. **`cloud explain --bucket <name>`** shows the plan row, the app that declares
   the bucket's `host`, DNS and certificates for every serving host, and the
   host and bucket gate rows.
7. **Admin Access tab** lists buckets with public/private and the grants that
   satisfy them. Derived rows never render an edit control.

Bucket data is **not** in the graph. The graph stores intent (access, host,
quota, TTL); the cell stores objects. A graph restore restores who may read a
bucket, not the bytes.

## 10. Project layout

The store is an app, because bundles are the only supported deploy path and the
store is a user-facing service, not a gateway primitive. It opens `store/main`
itself; it does not touch `cloud/main`.

```
apps/store/
  index.js                 export const fetch
  server/app.js            wire cell, auth client, routes
  server/config.js         env + defaults
  server/objects.js        put/get/head/delete against the cell or a root
  server/folder.js         read-only filesystem buckets (`spec.root`)
  server/blobs.js          incoming, hash, rename, refs, sweep
  server/list.js           prefix/delimiter/cursor
  server/access.js         session + bucket decision (cached)
  server/tokens.js         store JWT verify/mint (reuses rt:deploy/auth)
  server/routes.js         HTTP dispatch
  server/cache.js          ETag, conditional, cache-control
  server/range.js          single range parse
  server/browse.js         HTML listing
  public/store.css         page styles
  public/browse.js         upload/delete/drop client
  buckets/                 one JSON record per bucket (`releases`, `movies`)
  tests/                   unit + integration
```

Each file stays inside the house cap. The cell schema and queries live in
`server/objects.js`; there is no second store abstraction.

Deployment:

```json
{
  "kind": "app",
  "name": "store",
  "spec": {
    "hosts": { "@pr": ["storage.example.com"] },
    "entry": "index.js",
    "access": {
      "public": false,
      "grants": [{ "tag": "@releases:reader", "label": "Releases reader" }],
      "require": { "any": ["@releases:reader"], "all": [] }
    }
  }
}
```

and the bucket:

```json
{
  "kind": "bucket",
  "name": "releases",
  "spec": {
    "host": "storage.example.com",
    "hosts": ["storage.example.com"],
    "cache": { "maxBytes": 1073741824, "maxObjects": 10000, "ttl": 86400 },
    "access": { "public": false, "require": { "any": ["@releases:reader"] } }
  }
}
```

Both hosts are behind the app's host gate; the bucket gate applies after it.

`jsrex cloud deploy --only store` ships code; `jsrex cloud put` + `apply --gate`
ships access; `jsrex store put` ships bytes. Three planes, three commands.

## 11. This plus jsrex is a CDN

The origin path is already the hard part:

```
client ── h2/h3 ──▶ gateway (TLS, SNI, cert sync)
                      └─ app worker `store`
                           ├─ auth: /api/session?bucket=
                           ├─ cell: store/main (SQLite, replicated metadata)
                           └─ blob: <root>/blobs/<sha256>  ── file() zero-copy
```

- HTTP/3 and HTTP/2 are served today; no nginx, no Varnish.
- `file()` is a zero-copy response; an arena-backed upload is the missing half.
- ETag + immutable URLs + `Cache-Control` are the CDN contract.
- Range makes video seeking work without transcoding segments.

First tenants, in order:

1. **`releases`** — the artifacts already on node disk
   (`apps/releases/sites/*/manifest.json`). The store replaces the manifest
   with a bucket listing, adds ETags, ranges and a stable versioned URL.
2. **`media`** — publish finished HLS segments/playlists instead of keeping
   every cache artifact ephemeral. The on-demand transcode cache stays; the
   store is for the durable result.
3. **Static site assets** — public site apps like `cv` and `auth` can publish
   hashed assets to a bucket if the app table is the wrong shape for them. This
   is optional; apps already serve their own files.

What this is not: a global anycast CDN. It is a fast origin with correct cache
semantics, plus DNS-level placement and, later, blob replication. Calling it a
CDN is honest for the origin edge; it is not honest for 200 PoPs.

## 12. Operations

**Backup.** The cell snapshots/export (`op_cell_export_snapshot`) cover
metadata and inline bodies. Spilled blobs are a directory of immutable files:
`tar`/`rsync` them. Restore the cell first, then the blob directory; a missing
blob is a 404, never a corrupt response. Verify with a sample GET per bucket,
not by counting files.

**GC.** `ttl` expires objects at read and in the sweep; `incoming/` older than
one hour is removed; blobs with `refs = 0` older than `orphanTtl` (default 7
days) are unlinked. The sweep is one SQL query plus one unlink loop, not a
recursive directory walk.

**Quotas.** `usage` is the only counter. A PUT checks `usage.bytes + size <=
maxBytes` and `usage.objects + 1 <= maxObjects` in the same transaction that
writes the row. A bucket over quota returns `413`, not a silent partial write.

**Rate limits.** Reuse `createDeployGuard` with `principal = token jti` and a
`bucket:<name>` scope. Reads are not rate-limited per IP in v1; the gateway's
connection limits apply.

**Observability.** One journal line per write (`put|del bucket key bytes
etag`), one per error, nothing per read. `op_core_ring_stats` already exposes
fds/reactors; the store adds no counters endpoint. A `store` heartbeat line once
per five minutes: objects, bytes, blobs, orphans.

## 13. Runtime work required

Ordered by whether the store is correct without it.

| # | Work | Why | Where |
| --- | --- | --- | --- |
| 1 | Streaming file writer (`op_io_open` exported, write loop, `fsync`) | uploads larger than memory; durable blob before commit | `js/rt/io.js`, `crates/rt-io` |
| 2 | `file(path, { offset, length })` | zero-copy ranges; the copy fallback is correct but costs bandwidth | `js/rt/net/file.js`, `op_net_file_info` |
| 3 | `HEAD` `content-length` fix | `HEAD` is core to a store and to CDN probes | `crates/rt-core/src/engine/server/tx.rs` |
| 4 | MIME table entries (`.apk`, `.zip`, `.7z`, `.tar.gz`, fonts) | artifacts are the first tenant | `js/rt/apps/static.js`, `js/rt/net/file.js` |
| 5 | `op_io_fsync` (or a `durable` flag) | rename is atomic, not durable | `crates/rt-io` |

Items 1–3 are the difference between a demo and a store. They are small,
scoped changes to existing tracks, not a new crate.

## 14. Non-goals for v1

- SigV4 and AWS SDK wire compatibility.
- Multipart upload, and objects above the single-PUT limit.
- Object versioning. Content addressing dedupes identical bytes; it does not
  keep history. A `version` bucket (write-only, append) is the later shape.
- Per-object ACLs. Access is per bucket.
- Cross-node strong consistency for blobs.
- Global edge caching and anycast.
- Arbitrary metadata search. `meta` is returned, not indexed.
- Public writes. Ever, in this design.

## 15. Remaining work and gates

The v1 gates (bucket schema, cell, HTTP, loud public) are green, and the CLI
exposes `ls`, `buckets`, `put`, `get`, `stat`, `rm`, `url` and `tree`.
Remaining:

- **Machine access.** Store tokens and presigned reads. An expired token is
  `401`; a token scoped to `bucket:a` cannot write `bucket:b`.
- **The honesty gap.** Streaming upload, zero-copy ranges, multipart and blob
  replication. The streamed upload path and the buffered path must produce the
  same ETag for the same bytes.
- **Placement and virtual-host buckets.** Optional; the origin still serves a
  single host by default.

Quota and GC gates stay as written in §11: a quota breach is `413` with no
partial object, and an orphan blob is collected only after `orphanTtl`.

The repo gate still applies: `sh scripts/test.sh`,
`cargo test -p rt-core --features engine`, `jsrex test 'js/test/**/*.smoke.js'`,
plus `jsrex test apps/store/tests`.

## 16. Open questions

1. **Name.** `store` is descriptive; `rexstore` fits the `rex-*` service
   naming, `blobs` understates it. The record kind should not change later.
2. **SQL cell vs paged KV.** This draft chooses SQL. If SQLite cells are not
   enabled on every node, the fallback is a paged `scan(start, limit)` in
   `rt:cells`, which is a contract change of its own.
3. **Inline threshold.** 64 KiB keeps a static site in one cell log and spills
   media. 256 KiB reduces file count for image-heavy buckets at the cost of log
   size. Measure before freezing.
4. **Public list default.** On (`true`) is the "browsable everything" answer.
   Off is the conservative answer. The draft keeps it on and makes
   `list: false` explicit.
5. **Range.** Native `file` offset vs a JS slice. The copy is correct today;
   the native range is the point of the exercise.
6. **Blob replication.** Fetch-on-replay from the origin, or a separate
   sender/receiver over `rt:cells`' replicator. The former is simpler and
   slower; the latter needs a blob manifest.
7. **`releases` migration.** Replace the manifest page or serve the same files
   from a bucket behind it. The second is a smaller change and proves the store
   without breaking `defy.example.com`.
8. **SigV4.** A later adapter, never in the core path.

## 17. Decisions this draft makes

- Buckets are graph records; objects are cell rows; bytes are content-addressed
  files. Intent, metadata and data are three planes.
- One SQL cell, not a cell per bucket.
- The source host is authoritative; other hosts are bounded read-through caches.
- The store hosts are auth-gated; the host gate runs first, the bucket gate
  second. `public` only changes cache headers and listing inside an
  authenticated host.
- Private is the default; public requires a typed confirmation, an audit record,
  a red UI and a URL printed before it goes live.
- No new engine crate. One new app, one small `rt:net`/`rt:io` extension, one
  contract change.
- S3-like means buckets, keys, ETags, listing and conditional requests — not
  SigV4, multipart or ACLs.
