# TLS and multi-host certificates

jsrex binds **one listener** and selects a certificate per handshake from the
client's SNI name. A pushed host can be given a certificate at runtime without
rebinding the listener or restarting the process.

## One listener, many hosts

```js
import { serve, Response } from 'rt:std'

serve(
  {
    host: '0.0.0.0',
    port: 443,
    tls: {
      default: { certPath: '/srv/certs/default.pem', keyPath: '/srv/certs/default.key' },
      identities: [
        { names: ['www.example.com'], certPath: '/srv/certs/www.example.com.pem', keyPath: '/srv/certs/www.example.com.key' },
        { names: ['*.api.example.com'], certPath: '/srv/certs/_wildcard.api.example.com.pem', keyPath: '/srv/certs/_wildcard.api.example.com.key' },
      ],
    },
  },
  (request) => new Response('ok'),
)
```

- `names` are exact (`www.example.com`) or wildcard (`*.example.com`).
- An exact name beats a wildcard; a wildcard matches exactly one label and never
  the apex (`example.com` needs its own entry).
- The **default** identity is presented when SNI is absent or no name matches.
  It is configured when the listener is bound and is not replaced by runtime
  identity updates.
- Matching is case-insensitive.

## File layout

`createCertStore` uses a directory convention:

```
/srv/certs/
  default.pem             default identity (configured on the listener)
  default.key
  www.example.com.pem
  www.example.com.key
  _wildcard.example.com.pem
  _wildcard.example.com.key
  legacy.example.crt      .crt is accepted as a certificate extension
  legacy.example.key
```

The host is lowercased. A wildcard replaces `*` with `_wildcard`, so
`*.example.com` is stored as `_wildcard.example.com.*` — the same sanitization
deploy staging uses for app directories. Certificates may be `.pem` or `.crt`;
keys are `.key`.

## Certificate store

```js
import { createCertStore } from 'rt:std' // or 'rt:deploy'

const certs = createCertStore({
  dir: '/srv/certs',
  strict: false,
  default: { certPath: '/srv/certs/default.pem', keyPath: '/srv/certs/default.key' },
  onError: (error) => console.error('certs:', error.message),
  hostPattern: /^(\*\.)?[a-z0-9.-]+$/,
})

certs.attach(server)
await certs.bind('new.example.com')
await certs.unbind('old.example.com')
await certs.reload()
await certs.sync()  // discover files added/removed in the directory
certs.list()        // ['new.example.com']
certs.identities()  // [{ names: ['new.example.com'], cert, key }, …]
certs.default()     // the separate default identity, or null
```

- `attach(server)` remembers the `serve()` handle and applies the current set.
- `bind(host)` reads `<host>.pem`/`.crt` and `<host>.key`, adds
  `{ names: [host], cert, key }`, and calls `server.setIdentities([...])`.
- `unbind(host)` removes the host and re-applies the set.
- `reload()` re-reads every bound file-backed certificate and swaps the set; a
  host whose files disappeared keeps its previous identity in non-strict mode.
- `sync()` scans the directory, loads new `<host>.pem|.crt` + `.key` pairs,
  removes hosts whose files are gone (`{ prune: false }` keeps them), and swaps
  the set in one call. It is the hot-reload primitive for a provisioner that
  drops a new identity into the directory; poll it or call it from a hook.
- `list()` returns the hosts currently bound.
- `identities()` returns the per-host identities passed to the server.
- `default()` returns the default identity supplied to the store. It is never
  included in the per-host set because the runtime op replaces SNI identities
  only; pass it to `serve({ tls: { default } })` yourself.

`options`:

| option | meaning |
| --- | --- |
| `dir` | certificate directory (required) |
| `default` | identity spec (`{ cert, key }` or `{ certPath, keyPath }`), kept separate |
| `strict` | `true`: a missing certificate throws; `false`: report and continue |
| `onError` | called with the `Error` for every missing/unreadable certificate |
| `hostPattern` | `RegExp` (or predicate) a host must match before lookup |

In non-strict mode `bind` returns `{ host, bound: false }` when the files are
missing; it never binds a certificate that does not cover the host. In strict
mode the same case throws an `Error` naming the expected paths.

## Deploy integration

A deploy target can own a cert store and bind a host as part of a push:

```js
const certs = createCertStore({ dir: '/srv/certs', strict: false })

const node = await deployServe({ root: '/srv/apps', port: 443, certs })
```

`deployServe({ certs })` calls `certs.attach(server)` on the bound listener,
`certs.bind(host)` before the bundle is installed (a strict bind failure aborts
the push while the old route keeps serving), and `certs.unbind(host)` when a
host is removed. The store reaches the listener
through the handle's `setIdentities`, not through a second `serve()` call.

The JS handle exposes:

```js
server.setIdentities(identities) // atomically replace SNI identities
server.identities()              // the currently installed SNI identities
server.reload()                  // re-read file-backed identities configured at serve()
```

## Hot reload semantics

The native op `op_http_set_identities(server, identities)` builds the identities
(validating every certificate against its names) and atomically swaps the live
resolver:

- Existing connections are untouched.
- Only new handshakes see the new set.
- The listener address and socket are unchanged.
- On any error — bad PEM, a certificate that does not cover a configured name,
  or an unknown server — the current set keeps serving and the error is returned.

`server.reload()` is narrower: it re-reads the files named in the original
`serve()` configuration. Use the cert store for hosts added later.

## SAN requirements

Each identity is validated at registration: the leaf certificate must cover
every name it is registered for.

- An exact name (`www.example.com`) must appear as a DNS SAN.
- A wildcard (`*.example.com`) requires the certificate to carry that wildcard
  SAN; a certificate for `a.example.com` cannot be registered as
  `*.example.com`.
- A certificate may cover several names; list them all in `names`.
- The chain in the certificate file must include the leaf plus any
  intermediates. The key file must match the leaf.

A mismatch fails the install/serve call instead of presenting a wrong
certificate to a client.

## Client certificates (mTLS)

A TLS listener can verify client certificates against a CA bundle:

```js
serve(
  {
    host: '0.0.0.0',
    port: 443,
    tls: {
      certPath: '/srv/certs/default.pem',
      keyPath: '/srv/certs/default.key',
      clientAuth: { caPath: '/srv/certs/clients-ca.pem', required: true },
    },
  },
  (request) => new Response('ok'),
)
```

`clientAuth` accepts exactly one CA source plus an optional mode:

| field | meaning |
| --- | --- |
| `ca` | inline PEM CA bundle |
| `caPath` | path to a PEM CA bundle (read when the listener binds) |
| `required` | `true` (default): a client certificate is mandatory; `false`: optional |

The native op fields are `clientCa` / `clientCaPath` and
`clientAuth: 'required' | 'optional'` (`'require'` is accepted as an alias).

**Trust semantics.** The bundle is the complete trust store for client
certificates. Every certificate in it is a trust anchor; a presented client
certificate must build a chain to one of them. Adding intermediates to the
bundle does not make the leaf trusted by itself.

- `required: true` rejects a client that sends no certificate (and one whose
  certificate does not chain to the bundle).
- `required: false` accepts an anonymous client, but still validates a
  certificate that is presented: an untrusted certificate is rejected.

Client authentication applies to the TLS listener for both HTTP/2 and HTTP/1.1.
It is ignored by cleartext listeners (`h2c` and plain HTTP). A bad CA bundle, a
mode with no CA, or both `ca` and `caPath` fail the `serve` call instead of
starting with an unintended policy.

Runtime identity updates (`server.setIdentities`, `server.reload`) swap only the
**server** certificates. The client-certificate verifier lives on the listener
configuration, so a hot swap never drops client authentication. The CA bundle
itself is read at bind time; changing it requires rebinding the listener.

**Not included.** There is no CRL or OCSP revocation checking, no per-client
identity mapping into the request handler, no authorization based on the client
certificate's subject/SAN, and no automatic rotation or watching of the CA
bundle.

## Issuance

The runtime itself does not order certificates. `rt:acme` is the shared client:
HTTP-01 (an ephemeral listener or a webroot) and DNS-01 (a hook or in-process
callbacks), with one cache keyed by `(directory, name set)`. `jsrex serve`
composes it for development, and a deploy node's cert service composes the same
engine against its derived plan; both feed the store through
`server.setIdentities` / `server.reload`, so the hot-swap rules above apply.

Development leaflets and the local CA live in the XDG state directory and never
touch a deployed node's cert store. See [`dev-server.md`](./dev-server.md); a
deploy node's issuance path and its DNS-01 provider are covered by the deploy and
dnsrex documentation.
