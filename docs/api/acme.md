# `rt:acme` — certificate issuance

One engine used by the dev server and deploy nodes. Two challenge families:
HTTP-01 (an ephemeral listener or an existing webroot) and DNS-01 (an operator
hook or in-process callbacks).

```js
import { acmeCertificate, challengeType, webrootProvider } from 'rt:acme'
```

## `acmeCertificate(options)`

```js
const result = await acmeCertificate({
  dir: '/var/lib/jsrex/acme',
  names: ['example.com', 'www.example.com'],
  email: 'ops@example.com',
  production: true,
  challenge: 'http-01',
  webroot: '/srv/www',
})

result.tls      // { cert, key } — ready for serve({ tls })
result.cert     // PEM
result.key      // PEM
result.names
result.directory
result.challenge
result.renewAt  // when the cache should be renewed
result.renewed  // true when this call issued
```

### Options

| Key | Meaning |
| --- | --- |
| `dir` | Cache and account directory (required) |
| `names` | Domains to certify (required, non-empty) |
| `email` | Account contact |
| `directory` | ACME directory URL (overrides staging/production) |
| `production` | Must be `true` for production; the default is the staging directory |
| `challenge` | `'http-01'`, `'dns-01'`, or a list to try in order |
| `webroot` | Serve HTTP-01 from an existing directory |
| `port` | Ephemeral HTTP-01 listener port |
| `hook` / `exec` | DNS-01 operator hook |
| `present`, `cleanup`, `wait` | In-process DNS-01 callbacks |
| `renewAfter` | Cache lifetime in milliseconds (default 30 days) |
| `force` | Ignore the cache and issue |

The cache is keyed by `(ACME directory, sorted name set)`, so staging and
production never overwrite each other.

## `challengeType(names, options)`

Chooses the challenge family for a name set. Returns `'http-01'` or `'dns-01'`
and is useful for validating a config before an order.

## `webrootProvider(root)`

An HTTP-01 provider that writes challenge files under `root`:

```js
const provider = webrootProvider('/srv/www')
// provider.present({ token, key }), provider.cleanup({ token })
```

## DNS-01

```js
const result = await acmeCertificate({
  dir: cacheDir,
  names: ['*.example.com'],
  challenge: 'dns-01',
  hook: '/usr/local/bin/acme-dns-hook',
})
```

The hook receives `ACME_CHALLENGE`, `ACME_DOMAIN`, `ACME_RECORD`, `ACME_VALUE`,
`ACME_TOKEN`, `ACME_WILDCARD`, `CERTBOT_DOMAIN`, `CERTBOT_VALIDATION` in its
environment. In-process callbacks are the alternative:

```js
acmeCertificate({
  dir,
  names,
  challenge: 'dns-01',
  present: async ({ domain, record, value }) => setRecord(domain, record, value),
  cleanup: async ({ domain, record }) => removeRecord(domain, record),
})
```

## Notes

- Wildcards require DNS-01; HTTP-01 cannot validate them.
- Issuance runs over `fetch` on the ring; there is no certificate daemon.
- The dev server uses the same function with a local CA — see
  [`rt:dev`](./dev.md). Production lifecycle (rotation, CRL/OCSP) stays external.
