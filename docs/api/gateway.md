# `rt:gateway` — a composed deploy node

One call binds the deploy listener, HTTP/3 over the same handler, and the
plain-HTTP front (ACME webroot + redirect). Static sites, the control site,
`/_health`, `/_cloud` and the fallback are configuration, not code.

```js
import { startGateway } from 'rt:gateway'

const gateway = await startGateway({
  host: '::',
  httpsPort: 443,
  httpPort: 80,
  appsRoot: '/var/lib/jsrex/apps',
  keys,
  tls: { dir: '/run/tls', reload: true },
  cloud: { host: 'hazel.example' },
  control: { host: 'control.example' },
  sites: { 'example.com': '/srv/www' },
  fallback: 'not-found',
})
```

## `startGateway(options)`

| Option | Meaning |
| --- | --- |
| `host`, `httpsPort`, `httpPort` | Listener addresses |
| `appsRoot` | Bundle root |
| `keys` | Trusted deploy JWKs |
| `tls` | `{ dir, defaultHost, certPath, keyPath, reload, reloadSignal }` |
| `cloud` | `{ host, store, handler }` for the cloud API and `/_health` |
| `control` | Headscale-style control site (`control: { host }`) |
| `sites` | `{ host: dir }` static sites |
| `fallback` | `'not-found'` or `{ host, keepOriginalHost }` |
| `routes(router)` | Extra routes |
| `onDeploy`, `afterStart` | Hooks |
| `gc`, `onGc` | Bundle pruning |
| `diagnostics` | Serve the probe control plane (default `true`; `false` disables it) |
| `metrics`, `inspect`, `onProbe` | Probe inputs, passed to `deployServe` |

### Return

| Member | Meaning |
| --- | --- |
| `node` | The deploy node (`deployServe` handle) |
| `h3` | The HTTP/3 listener |
| `http` | The plain-HTTP front |
| `certs` | The certificate store |
| `refreshIdentities()` | Re-read identities and swap them in |

`afterStart({ node, h3, http, certs, refreshIdentities })` runs once everything
is listening.

## What it composes

1. **HTTPS deploy listener** — `deployServe` on `httpsPort`, including the
   authenticated probe control plane (`jsrex health`, `status`, `attach`).
2. **HTTP/3** — `rt:quic` over the same `node.handler`.
3. **Plain HTTP front** — the ACME webroot (`/.well-known/acme-challenge/`),
   optional redirect to HTTPS, and the control/static fallback.
4. **Cloud API** — `/_health` and `/_cloud` scoped to the configured host.
5. **Static sites** — host → directory, served by `staticHandler`.

Security headers (HSTS, `x-content-type-options`, …) are applied by the front.

## Dynamic TLS

With `tls.dir`, the gateway watches the certificate directory, keeps the
identities in sync, and calls `refreshIdentities()` when they change. A file
backed identity is re-read without rebinding.

## Notes

- This module is a composition, not a new server. Every piece is the same code
  documented in [`rt:deploy`](../deploy/deploy.md), [`rt:quic`](./quic.md) and
  [`rt:net`](./net.md).
- Deploy and HTTP/3 share one handler, so an app behaves identically on both
  transports.
