# Development server

`jsrex serve` is `jsrex run`, plus a listener, a static fallback and **one TLS
concept**. The entry is explicit, the server is a property, and certificates are
a provider choice rather than a mode.

## One TLS concept

`tls` selects a provider. The CLI spells the common ones as flags:

| provider | what it does | CLI shorthand |
| --- | --- | --- |
| `off` | plain HTTP | default |
| `local` | CA + leaf for local names | `--https` |
| `acme` | ACME certificate, cached | `--acme DOMAIN` |
| `cert` | an explicit certificate | `--cert FILE --key FILE` |

The same model as an API/config object:

```js
{ provider: 'local', names: ['localhost', 'dev.test'], trust: true }
{ provider: 'acme', names: ['app.example.com'], challenge: 'http-01' }
{ provider: 'acme', names: ['*.example.com'], challenge: 'dns-01', hook: './dns-hook' }
{ provider: 'cert', certPath: '/run/tls/cert.pem', keyPath: '/run/tls/key.pem' }
{ provider: 'auto' } // local for loopback, ACME for public names
```

`--https`, `--acme` and `--cert/--key` are shorthands for those providers.
`--trust` only applies to `local`; `--renew` forces a reissue for either provider.

## The CLI

```sh
jsrex serve                          # static files from cwd
jsrex serve ./public                 # static directory
jsrex serve ./app.js                 # exported handler + static fallback
jsrex serve ./app.js --https         # local CA certificate
jsrex serve ./app.js --https --trust # local CA, trusted in the NSS store
jsrex serve ./app.js --watch         # supervisor restarts on change
jsrex serve --acme app.example.com   # staging ACME, HTTP-01
jsrex serve --acme '*.example.com' --acme-hook ./dns-hook # staging ACME, DNS-01
jsrex serve --acme app.example.com --acme-prod --renew    # production, forced
```

| flag | meaning |
| --- | --- |
| `--host HOST` | bind address (default `127.0.0.1`) |
| `--port N` | listen port (default `8000`) |
| `--https` | local provider |
| `--trust` / `--untrust` | install/remove the local CA in the user NSS store |
| `--cert FILE` / `--key FILE` | explicit certificate provider |
| `--acme DOMAIN` | ACME provider (repeatable) |
| `--acme-challenge http-01\|dns-01` | override the automatic challenge choice |
| `--acme-hook CMD` | DNS-01 hook, invoked as `CMD add` / `CMD remove` |
| `--acme-hook-wait MS` | wait after publishing a DNS record |
| `--email ADDR` | ACME account contact |
| `--acme-prod` | production ACME directory (default staging) |
| `--acme-directory URL` | explicit directory (Pebble, private CA, …) |
| `--acme-port N` | HTTP-01 challenge port (default `80`) |
| `--renew` | ignore the cache and reissue |
| `--tls-dir DIR` | certificate/account cache (default `<state>/dev-tls`) |
| `--watch` | restart when the served tree changes |

`--cert/--key`, `--https` and `--acme` are mutually exclusive. `--trust` and
`--untrust` are mutually exclusive, and neither applies to ACME.

## Config

A `.jsrex.json` may carry a `serve` section. Explicit flags/API options win;
paths are relative to the config file:

```json
{
  "node": "node-a",
  "serve": {
    "host": "127.0.0.1",
    "port": 8000,
    "https": true,
    "trust": "user",
    "acme": {
      "names": ["app.example.com"],
      "challenge": "dns-01",
      "hook": "./dns-hook",
      "email": "you@example.com",
      "production": false
    }
  }
}
```

Config discovery walks up from the served root to the nearest `.jsrex.json`.
`jsrex serve --config path.json` reads an explicit file; the API can pass
`config: { ... }` directly.

## The API

```js
import {
  createDevServer,
  localCertificate,
  trustLocalCa,
  untrustLocalCa,
  acmeCertificate,
} from 'rt:dev'

const server = await createDevServer({
  root: './public',
  entry: './app.js',       // optional; no entry means static only
  host: '127.0.0.1',
  port: 8000,
  tls: { provider: 'local', trust: true },
  watch: false,
})

server.url                 // https://127.0.0.1:8000/
server.entry               // resolved entry, or null
server.root                // served directory
server.tls                 // TLS config, or null
server.trust               // { ok, method, caPath, … } or null
server.acme                // { names, challenge, directory } or null
server.renewAt             // next cached-certificate renewal, or null
server.close()
```

An entry module may export `fetch(request)`, `default.fetch(request)`, or
`default(request)`. If it exports none of those, the server falls back to
`staticHandler(root)`. `jsrex serve` owns the listener; a module that calls
`serve()` itself is a `jsrex run` module.

### Local CA

```js
const { tls, caPath, dir, reissued } = await localCertificate({
  dir: '/home/me/.local/state/jsrex/dev-tls',
  names: ['localhost', '127.0.0.1', 'dev.test'],
  force: false,
})

const trusted = await trustLocalCa({ dir, scope: 'user' })
await untrustLocalCa({ dir, scope: 'user' })
```

The CA directory is mkcert-compatible: `rootCA.pem` + `rootCA-key.pem`, leaf
`cert.pem` + `key.pem`, keys `0600`. `scope: 'user'` installs into the NSS store
(`~/.pki/nssdb`, Chromium/Chrome) without root. `scope: 'system'` runs
`mkcert -install` with `CAROOT` for the system/browser stores; that may ask for
privileges. `trust: true` is `scope: 'user'`. A leaf is reused for 30 days;
`force` (or `--renew`) reissues.

### ACME

```js
const cert = await acmeCertificate({
  names: ['app.example.com'],
  email: 'you@example.com',
  challenge: 'http-01',  // or { type: 'dns-01', hook: '/path/hook', wait: 2000 }
  port: 80,
  dir: '/home/me/.local/state/jsrex/dev-tls',
  production: false,     // staging unless true
})
```

- The challenge is `dns-01` automatically when any name is a wildcard, else
  `http-01`.
- **HTTP-01** binds `[::]:<port>` (dual-stack) and answers only
  `/.well-known/acme-challenge/<token>`. When a front already owns the port,
  pass `challenge: { type: 'http-01', webroot: '/srv/acme' }` instead: the
  engine writes tokens under `<webroot>/.well-known/acme-challenge` and removes
  them after the order.
- **DNS-01** calls the hook twice:
  `CMD add` and `CMD remove`, with these environment variables:
  `ACME_DOMAIN`, `ACME_RECORD`, `ACME_VALUE`, `ACME_TOKEN`, `ACME_WILDCARD`,
  plus `CERTBOT_DOMAIN` / `CERTBOT_VALIDATION` for hooks written for certbot.
  `wait` adds a propagation delay after `add`. An in-process provider can pass
  `present(entry)` / `cleanup(entry)` instead; `entry` carries the same fields.
- The account key and certificate are cached in `dir`. The cache is one entry
  per `(directory, name set)`: a staging certificate is never reused for
  production, and a test name cannot evict another name's certificate. The
  default renewal window is 30 days; `force` (or `--renew`) is the only way to
  request a new order.
- Staging is the default. `production: true` (or `--acme-prod`) is an explicit
  opt-in; `config.json` `acme.production` supplies the default when neither is
  given. An explicit `directory` overrides both.
- **Quotas.** Production ACME has real rate limits. Normal runs reuse the cache;
  `--renew` in a loop (or a deploy that deletes `--tls-dir` on every start)
  does not. Keep staging for development and reserve `--acme-prod` for the
  final check.
- Port 80 needs `CAP_NET_BIND_SERVICE`. A transient unit is the least invasive
  way to grant it:

  ```sh
  systemd-run --collect --unit=jsrex-dev \
    --property=AmbientCapabilities=CAP_NET_BIND_SERVICE \
    --property=User="$USER" --property=WorkingDirectory="$PWD" \
    jsrex serve ./app.js --acme app.example.com --email you@example.com
  ```

  `--acme-port N` is available for an ACME server that does not use port 80.

## Boundaries

- **Production is untouched.** Dev certificates live in the state root
  (`<state>/dev-tls`, override with `--tls-dir`), never in a served root. The
  state root is `JSREX_STATE_DIR`, else XDG, else `/var/lib/jsrex` for a system
  service. A deployed node runs the same engine as its own service against its
  own identity directory; the dev paths never reach it.
- **No silent system trust.** `--trust` writes the user NSS store only.
  `scope: 'system'` runs mkcert and may prompt.
- **No bundling, no transpiling.** `serve` runs the entry as the loader sees it.
  Imports resolve through the same import map as `jsrex run`.
- **Static files are static.** The dev server reuses `staticHandler`, including
  its method check and `..` rejection, and adds a dev-only dotfile guard
  (`.well-known` stays reachable for ACME).
- **Watch is a restart.** Timers and module state do not survive a reload.
- **The dev surface is not the production service.** `jsrex serve --acme`
  orders for a dev listener and renews inside the cache window; the gateway's
  cert service owns plan comparison, installation and pruning.
