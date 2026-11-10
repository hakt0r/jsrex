# `rt:deploy` — deploy bundles, auth and placement

The library behind `jsrex deploy` and a deploy node. A node is an ordinary
listener plus a durable app table; it learns about an app when the bytes arrive.

```js
import {
  deploy, deployServe,
  packBundle, parseBundle, validateImportMap,
  authenticate, verifyToken, signDeployToken, generateDeployKey,
  scopeAllows, capAllows,
  createDeployGuard, createCellGuardStore, createCellLocks,
  createCertStore, createPlacement, probe, diagnostics,
  health, status, debug,
} from 'rt:deploy'
```

## deployServe

```js
deployServe(options)
```

Bind a deploy listener, restore persisted routes, and accept new bundles at
`/_deploy`.

```js
import { deployServe } from 'rt:std'
import { readFile } from 'rt:io'

const { keys } = JSON.parse(await readFile('/etc/jsrex/deploy-key.pub.json', { encoding: 'utf8' }))

const node = await deployServe({
  root: '/var/lib/jsrex/apps',
  keys,
  port: 443,
  tls: { certPath: '/run/tls/cert.pem', keyPath: '/run/tls/key.pem' },
})
```

No host or app is named in the module. Apps arrive as `JSRX1` bundles, are
verified and staged, run in their own worker, and replay after a restart.

| Option | Meaning |
| --- | --- |
| `root` | Bundle root (absolute) |
| `apps` | An app table you opened yourself |
| `cell`, `name`, `memory` | App-table cell selection |
| `keys` | Trusted Ed25519 JWKs (public) |
| `token`, `validate` | Static token / custom validator |
| `lease` | Durable ownership lease |
| `placement` | Health-aware forwarding |
| `certs` | A cert store to attach per-host identities |
| `routes(router)` | Add health checks/proxies before the control endpoint |
| `fallback` | Replace the app table's 404 |
| `gc`, `onGc`, `onLeaseLost`, `onDeploy` | Hooks |
| `diagnostics` | Serve the probe control plane on `/_deploy` (default `true`) |
| `metrics`, `inspect`, `onProbe` | Probe inputs (`status`, `attach`, audit) |
| `port`, `tls`, `h2c`, `host`, `reusePort`, `threads` | Listener options |

### Handle

| Member | Meaning |
| --- | --- |
| `server` | The underlying listener |
| `apps` | The app table |
| `handler` | The full request handler |
| `deploy` | The control endpoint, including probe-kind dispatch |
| `diagnostics` | The probe control plane (or `null`) |
| `probe(options)` | Mount the probe routes |
| `close()` | Stop the server and every app worker |

## deploy

```js
deploy(options)
```

The control endpoint used by `deployServe`: it authenticates a push, validates
and stages the bundle, updates the app table, and returns the plain
`(request) => Response` handler. Mount it yourself only if you are composing a
listener; `deployServe` already does.

## Bundles

```js
const bytes = await packBundle({
  host: 'site.example',
  entry: 'main.js',
  files: [{ path: 'main.js', bytes: source }],
})

const bundle = await parseBundle(bytes)
// { host, entry, version, files }
```

The format is `JSRX1` magic + a JSON header + concatenated file bytes. The
version is the SHA-256 of the body; a mismatch is rejected.

`validateImportMap(map)` checks an import map before a bundle is staged.

## Auth

Tokens are Ed25519 JWTs scoped to hostnames and expiring after a TTL.

```js
const { privateJwk, publicJwk } = await generateDeployKey()

const token = await signDeployToken({
  key: privateJwk,
  scope: ['site.example'],
  ttl: 3600,
})

const principal = await verifyToken(token, { keys: [publicJwk] })
if (!scopeAllows(principal, 'site.example')) deny()
```

| Export | Meaning |
| --- | --- |
| `generateDeployKey()` | `{ privateJwk, publicJwk }` |
| `signDeployToken(options)` | Mint a scoped token |
| `verifyToken(token, options)` | The principal, or `null` |
| `authenticate(request, config)` | The principal from a bearer header |
| `scopeAllows(principal, host)` | Host scope check (supports `*.`) |
| `capAllows(principal, cap)` | Capability check |

The node holds only public keys; the private key never leaves the machine that
mints tokens. A token scoped to `site.example` cannot deploy, list or remove
another host.

## Guards, locks and certs

```js
const guard = createDeployGuard(options)        // replay/revocation/rate limit
const store = await createCellGuardStore({ cell })
const locks = createCellLocks({ cell })
const certs = createCertStore({ dir: '/run/tls' })
await certs.sync()
await certs.bind('site.example')
```

## `createPlacement(options)`

Health-aware forwarding across nodes.

```js
const placement = createPlacement({
  self: 'node-a',
  nodes: [{ id: 'node-a', url: 'https://a.example' }, { id: 'node-b', url: 'https://b.example' }],
  healthy: (id) => healthOf(id),
})
```

A request for a host owned by another node is forwarded; failover moves to the
next healthy node.

## Probes

```js
const node = await deployServe({ ...options, diagnostics: true })
node.probe({ interval: 5_000 })

health()   // readiness
status()   // runtime status
debug()    // inspectable detail
```

Probes are per-worker and do not survive a restart.

## Notes

- Re-deploy starts the new version, flips the route, then shuts the old worker
  down.
- A bundle with no `fetch` export is served as static files.
- `createPlacement` is re-exported from [`rt:apps`](./apps.md).
- See [deploy](../deploy/deploy.md) for the push story and
  [CLI nodes and tokens](../deploy/cli-config.md) for `jsrex node` / `jsrex token`.
