# `rt:http` — HTTPS, TLS and middleware

The TLS-aware superset of [`rt:net`](./net.md). A plaintext request delegates to
`rt:net`; an `https:`/`wss:` request or a `tls` option goes through the `rt-http`
crate over the ring.

```js
import {
  serve, fetch, sse, tunnel,
  compose, pipeline, preware, middleware, postware,
  parseCookies, serializeCookie,
  Request, Response, Headers, ServerSentEvent, upgrade,
} from 'rt:http'
```

## serve

```js
serve(config, handler)
```

```js
import { serve } from 'rt:http'
import { readFile } from 'rt:io'

const cert = await readFile('/run/tls/cert.pem', { encoding: 'utf8' })
const key = await readFile('/run/tls/key.pem', { encoding: 'utf8' })

serve({ host: '::', port: 443, tls: { cert, key } }, handler)
```

### TLS config

| Key | Meaning |
| --- | --- |
| `cert`, `key` | Inline PEM identity |
| `certPath`, `keyPath` | File-backed identity |
| `identities` | `[{ names, cert, key }]` or `[{ names, certPath, keyPath }]`, selected by SNI |
| `reload` | Watch file-backed paths and swap them in |
| `clientCa`, `clientCaPath` | CA for mTLS |
| `clientAuth` | `'require'` / `'optional'` (with `clientCa`) |

```js
serve({
  port: 443,
  tls: {
    identities: [
      { names: ['example.com', '*.example.com'], certPath: '/tls/example.pem', keyPath: '/tls/example.key' },
    ],
    reload: true,
  },
}, handler)
```

A wildcard name matches one label; the most specific identity wins.

### Cleartext alternatives

| Config | Behaviour |
| --- | --- |
| no `tls`, no `h2c` | Delegates to `rt:net` (HTTP/1.1) |
| `{ h2c: true }` | Prior-knowledge h2c with an HTTP/1.1 fallback |
| `{ adoptTls: channel }` | Serve TLS connections handed in over a channel |

### Handle

The same as `rt:net`, plus:

| Member | Meaning |
| --- | --- |
| `.reload()` | Re-read file-backed identities without rebinding |
| `.setIdentities(list)` | Atomically replace the SNI identities |
| `.identities()` | The currently installed identities |

### h2, h2c and HTTP/3

- HTTP/2 is negotiated by ALPN on TLS.
- h2c is explicit (`{ h2c: true }`), not auto-detected.
- HTTP/3 is a separate listener: [`rt:quic`](./quic.md).

## `fetch`

The same signature as the Web `fetch`, with `https://` going through the TLS
path. It streams the response body and follows redirects.

## `sse(source)`

The TLS-capable event-stream helper; same shape as
[`rt:net`'s `sse`](./net.md#sse).

## `tunnel(request, target)`

Answer an HTTP/1.1 `Upgrade` with `101` and splice the decrypted bytes to a plain
TCP upstream for the life of the connection.

```js
import { tunnel } from 'rt:http'

serve(443, (request) => tunnel(request, '127.0.0.1:9000'))
```

The connection is no longer HTTP after the response.

## Cookies

### `parseCookies(header)`

Parse a `Cookie` header into a plain object. Semicolon-separated parts are split
outside quotes, quoted values are unquoted and backslash escapes restored, and
empty or malformed parts are skipped. Empty input (or a non-string) returns `{}`.
Forbidden names (`__proto__`, `constructor`, `prototype`) are skipped, and the
first occurrence of a duplicate wins.

```js
import { parseCookies } from 'rt:http'

const cookies = parseCookies(request.headers.get('cookie') ?? '')
const sid = cookies.sid
```

```js
parseCookies('a=1; b=two; quoted="hello world"')   // { a: '1', b: 'two', quoted: 'hello world' }
parseCookies(';; a=1; novalue; =x; b=2')            // { a: '1', b: '2' }
```

### `serializeCookie(name, value, options = {})`

Serialize one `Set-Cookie` value. The name is trimmed; an empty name or one
containing `;`, `,`, whitespace or `=` returns `''`. The value is stringified,
control characters are stripped, and values outside the cookie-octet set are
quoted.

| Option | Meaning |
| --- | --- |
| `path` | `Path=` |
| `domain` | `Domain=` |
| `maxAge` (`max-age`) | Finite number → floored `Max-Age=` |
| `expires` | `Date` or string → `Expires=` |
| `httpOnly` | `true` adds `HttpOnly` |
| `secure` | `true` adds `Secure` |
| `sameSite` | `strict`/`lax`/`none` → `SameSite=Strict`/`Lax`/`None` |

```js
import { serializeCookie } from 'rt:http'

const setCookie = serializeCookie('sid', token, {
  path: '/',
  httpOnly: true,
  secure: true,
  sameSite: 'lax',
  maxAge: 3600,
})
```

Both helpers are re-exported by [`rt:std`](./std.md).

## Middleware

An onion over `{ request, response, state, signal }`. Every step may return a
`Response` to short-circuit.

```js
import { pipeline, preware, middleware, postware, Response } from 'rt:http'

const app = pipeline({
  preware: [
    ({ request, state }) => {
      state.started = performance.now()
      request.id = crypto.randomUUID()
    },
  ],
  middleware: [
    async ({ request }, next) => {
      if (request.headers.get('authorization') !== 'Bearer good') {
        return new Response('nope\n', { status: 401 })
      }
      return next()
    },
  ],
  postware: [
    ({ state }, response) => {
      response.headers.set('server-timing', `app;dur=${performance.now() - state.started}`)
      return response
    },
  ],
})

serve(3000, app((request) => new Response(`hello ${request.id}\n`)))
```

| Export | Signature |
| --- | --- |
| `preware(fn)` | `fn(context)` — before the handler |
| `middleware(fn)` | `fn(context, next)` — around the handler |
| `postware(fn)` | `fn(context, response)` — after the handler |
| `compose(...steps)` | `(request, next) => Response` |
| `pipeline({ preware, middleware, postware })` | `(handler) => handler` |

`state` is a fresh object per request for sharing between steps. Calling `next()`
more than once is safe; the chain runs once.

## Runtime plumbing

`__dispatch`, `flushHttpDispatch` and `flushHttpRespond` exist for the runtime
loop, not for applications: they apply one drained native batch and flush the
tick's responses. `rt:http` installs the flush functions on `globalThis` so the
bootstrap can reach them.

## Notes

- TLS is `rustls`; no `hyper` and no tokio socket enters the data path
  (ADR-0001).
- The decrypted request body is a `BufRef` aliased by a `Uint8Array` view —
  zero-copy.
- The h2 client reuses a connection sequentially; it does not multiplex.
