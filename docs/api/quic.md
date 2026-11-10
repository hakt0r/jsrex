# `rt:quic` — HTTP/3 over the ring

QUIC and HTTP/3 are driven by the runtime's own reactor (`quinn-proto` + `h3`),
never a tokio socket.

```js
import { serve, quicFetch, flushQuic } from 'rt:quic'
```

## `serve(options, handler)`

```js
import { serve } from 'rt:quic'

const server = serve({
  host: '::',
  port: 443,
  cert,
  key,
  maxConcurrentStreams: 256,
  idleTimeoutMs: 30_000,
}, (request) => ({ status: 200, body: 'hello\n' }))

server.close()   // HTTP/3 GOAWAY
```

### Options

| Key | Meaning |
| --- | --- |
| `host`, `port` | Bind address (default port `0`) |
| `cert`, `key` | PEM identity (required) |
| `identities` | `[{ names, cert, key }]` selected by SNI; `cert`/`key` stay the default |
| `maxConcurrentStreams` | Stream limit |
| `idleTimeoutMs` | Idle timeout |

### Handler

`handler(request)` receives a plain object:

```js
{
  id,        // stream id
  method,    // 'GET'
  url,       // absolute URL
  headers,   // Headers
  body,      // Uint8Array
}
```

It returns a `Response`-shaped object, a string, bytes, or a promise of one:

```js
handler(request) {
  return {
    status: 200,
    headers: { 'content-type': 'text/plain' },
    body: 'ok\n',
  }
}
```

A promised response is submitted when it settles without blocking the
connection's next request.

### Handle

| Member | Meaning |
| --- | --- |
| `.id`, `.port` | Listener identity |
| `.connectionCount()` | Live connections |
| `.setIdentities(list)` | Replace SNI identities |
| `.close()` | Graceful shutdown (GOAWAY) |

## `quicFetch(url, options = {})`

One HTTP/3 request.

```js
const response = await quicFetch('https://example.com/', {
  method: 'GET',
  headers: { accept: 'text/plain' },
  timeoutMs: 5000,
})
response.status   // 200
response.headers  // Headers
response.body     // Uint8Array
```

| Option | Meaning |
| --- | --- |
| `address` | Override the dial target (default: the URL host) |
| `serverName` | SNI name (default: the URL host) |
| `caPem` | Trust a private CA |
| `insecure` | Accept any certificate (loopback/dev only) |
| `timeoutMs` | Request deadline (default `30_000`) |

Verification is on by default with the Mozilla root store and hostname checking.

## `flushQuic()`

Runs one tick's dispatch for every live server. Installed as
`globalThis.__flushQuic`; the runtime loop calls it inside the tick's single
`batch()`. Applications do not call it.

## Notes

- `quicFetch` performs a handshake per request; it does not reuse a connection.
- HTTP/3 datagrams are blocked by the vendored `h3` build.
- `close()` on a server with in-flight promises waits for the batch to drain
  before the GOAWAY takes effect.
