# `rt:apps` — deployed app routing and objects

The runtime side of a deploy node: route a host to a running app worker, store
and serve content-addressed bodies, and host static files, CGI and FastCGI.

```js
import {
  openApps, openObjects, runApp,
  staticHandler, assetHandler, cgiHandler, fastCgiHandler,
  createPlacement,
} from 'rt:apps'
```

## `openApps(options)`

```js
import { openApps } from 'rt:apps'

const apps = await openApps({
  root: '/var/lib/jsrex/apps',
  name: 'routes',
  lease: { owner: 'node-a', ttl: 30_000 },
})

serve(443, apps.handler)
```

### Options

| Key | Meaning |
| --- | --- |
| `root` | Bundle root on disk |
| `name` | Cell id for the route table (default `'routes'`) |
| `cell` | Use an existing cell instead |
| `memory` | In-memory cell (tests) |
| `lease` | Acquire a durable lease (`{ owner, ttl, renewInterval }`) |
| `gc` | Periodic pruning (`{ interval, keep }`) |
| `onGc`, `onLeaseLost`, `onDeploy` | Hooks |
| `orphanTtl` | Seconds before an unreferenced body is reclaimed |

### Handle

| Member | Meaning |
| --- | --- |
| `handler(request)` | Match a host and forward to its app |
| `push(record)` | Deploy/start a version |
| `remove(host)` | Stop and delete a host |
| `list()` / `list('objects')` | Routes or objects |
| `load()` | Reload routes and bodies from the cell |
| `versions(host)` / `rollback(host)` | Version history |
| `gc()` | Prune old versions and bodies |
| `close()` | Stop every worker and release the lease |
| `objects` | The object store |
| `put/get/delete/purge/listObjects` | Body records |
| `acquireLease/renewLease/releaseLease` | Ownership |
| `owner`, `epoch`, `leased`, `fenced` | Lease state |

A route record is `{ host, dir, entry, version, … }`. A module exporting
`fetch(Request) -> Response` is the app contract; a bundle with no `fetch` is
served as static files. Re-deploy starts the new version, flips the route, then
shuts the old worker down.

## `openObjects(options)`

Content-addressed body storage on a cell.

```js
const objects = await openObjects({ root: '/var/lib/jrex/apps', maxRecords: 10_000 })

await objects.put({
  host: 'example.com',
  path: '/logo.png',
  method: 'GET',
  body: pngBytes,
  headers: { 'content-type': 'image/png' },
})

const record = await objects.get({ host: 'example.com', path: '/logo.png' })
```

| Method | Meaning |
| --- | --- |
| `put(record)` | Store and index a body |
| `get(query)` | Newest matching record plus `body` |
| `body(hash)` | Raw bytes for a hash |
| `delete(query)` | Remove matching records |
| `purge({ tag })` | Remove by tag |
| `list()` | All records, newest first |
| `gc({ now })` | Remove temporary/expired records |
| `reclaim({ ttl })` | Remove unreferenced bodies |

A query is `{ host, path, method }`, a hash string, or `{ hash }`.

## `runApp(app, options)`

Run a deployable module inside an app worker. The generated harness imports the
app and calls this; apps rarely call it directly.

```js
runApp(app, { channel, dir, host })
```

It adopts requests from the channel, calls `app.fetch` (or `app.default.fetch`,
or `app.default`), and signals readiness to the parent. A missing handler falls
back to `staticHandler`.

## `staticHandler(root)`

Serve a directory, with index fallback and content types.

```js
serve(3000, staticHandler('./public'))
```

## `assetHandler(options)`

Serve a browser app: `.jsx` modules transformed on request, the shared client
tree at `/_shared/`, the `/preact` runtime, fonts, the shared menu and
`/tailwind.css`, then static files from `root`.

```js
import { assetHandler } from 'rt:apps'

const assets = assetHandler({
  root: `${root}/public`,
  shared: `${root}/_shared/client`,
  base: root,
})
```

| Option | Meaning | Default |
| --- | --- | --- |
| `root` | Static root and the base for transformed `.jsx` | required |
| `shared` | Shared client tree (`preact/`, fonts) | required |
| `base` | Project root for `/_shared/*` and named assets | `root` |
| `files` | Extra `URL -> { path, headers? }` overrides | `{}` |
| `fallback` | `(request, path) -> Response \| null` before static files; return `null` to continue | none |
| `noStore` | Force `cache-control: no-store` on every response | `false` |

A `.jsx` module is transformed with the automatic runtime pointed at `/preact`.
`.js`, `.mjs`, `.css` and `.jsx` responses are always `cache-control: no-store`;
`noStore` extends that to every response.
The default `files` map is:

| URL | File |
| --- | --- |
| `/menu.js`, `/menu.css` | `<base>/_shared/registry/menu.*` |
| `/tailwind.css` | `<base>/_shared/tailwind.css` |
| `/nerd-font.ttf`, `/nerd-font.woff2` | `<shared>/nerd-font.*` |

Pass `fallback` to serve other roots or add routes; return `null` to continue to
the static handler, or return a `404` response to stop.

## `cgiHandler(options)` and `fastCgiHandler(options)`

```js
serve(3000, cgiHandler({ binary: '/usr/bin/php-cgi', env: { APP_ENV: 'prod' } }))

serve(3000, fastCgiHandler({ socket: '/run/php-fpm.sock', script: '/srv/app/index.php' }))
```

Both build the CGI environment (`REQUEST_METHOD`, `QUERY_STRING`, `PATH_INFO`,
`CONTENT_TYPE`, …) and parse the response head. `before(request, env)` can add
headers or reject.

## `createPlacement(options)`

Health-aware placement across nodes, re-exported from
[`rt:deploy`](./deploy.md#createplacementoptions).

## Notes

- Bodies are stored once by SHA-256 and referenced by record, so two routes can
  share a body.
- `openApps` requires a lease when `fenced: true`; a write from a stale epoch
  fails instead of silently winning.
- Route and object state live in durable cells, so a restart replays them.
