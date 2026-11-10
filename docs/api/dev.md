# `rt:dev` — the `jsrex serve` API

Everything a development server does lives here. The CLI only resolves flags;
the entry is explicit, the server is a property, and TLS is a resolved option
rather than a mode.

```js
import {
  createDevServer, localCertificate, acmeCertificate,
  trustLocalCa, untrustLocalCa, defaultTlsDir,
} from 'rt:dev'
```

## `createDevServer(options)`

```js
import { createDevServer } from 'rt:dev'

const dev = await createDevServer({
  entry: './app.js',
  root: './public',
  host: 'localhost',
  port: 3000,
  tls: 'local',        // 'local' | 'acme' | false / config
  watch: true,
})

console.log(dev.url)
// ...
dev.close()
```

### Options

| Key | Meaning |
| --- | --- |
| `entry` | Handler module (`export default (request) => Response`) |
| `root` | Static fallback directory |
| `host`, `port` | Listener |
| `tls` | `'local'` local CA, `'acme'`, or an explicit identity |
| `watch` | Restart on save |
| `challenges` | ACME challenge map |
| `onReady(state)` | Called after the listener is up |

### State

| Member | Meaning |
| --- | --- |
| `server` | The underlying listener |
| `root`, `entry`, `host`, `port` | Resolved target |
| `url` | `https://…` or `http://…` |
| `tls` | The resolved identity |
| `watch` | Whether reload is on |
| `trust` | Local CA trust result |
| `caPath` | Local CA path |
| `acme` | `{ names, directory, challenge }` |
| `renewAt` | Next ACME renewal |
| `close()` | Stop the server |

## `localCertificate(options)`

A certificate for `localhost`, `127.0.0.1`, `::1`, any `names`, and `host`,
issued by the runtime's local CA.

```js
const { tls, caPath, certPath, keyPath, names, reissued } = await localCertificate({
  names: ['app.test'],
  dir: defaultTlsDir(),
})
```

`options.force` reissues. The result is ready to pass to
`serve({ tls: { cert, key } })`.

## `acmeCertificate(options)`

The dev wrapper over [`rt:acme`](./acme.md): same engine, default cache directory
under the state root.

## Trust

```js
const result = await trustLocalCa({ scope: 'user' })
// result.ok, result.method, result.databases

await untrustLocalCa({ scope: 'user' })
```

Uses `mkcert` when available, then the user's NSS databases. `scope: 'system'`
installs into the system store and needs privilege.

## `defaultTlsDir()`

`<state>/dev-tls` — where the local CA and its certificates live.

## Notes

- The dev server is the same runtime as production: same `serve`, same signals,
  same loader. Only the certificate and the watcher differ.
- It is not a production provisioner. For a real node, use
  [`rt:acme`](./acme.md) with DNS-01 or an operator-managed certificate.
