# `rt:net` — HTTP/1.1, `fetch` and Web APIs

The plaintext networking surface, plus the Web API classes every other module
reuses.

```js
import {
  serve, fetch, router, proxy,
  Request, Response, Headers, file,
  sse, ServerSentEvent, EventSource,
  WebSocket, upgrade, ServerWebSocket,
  UdpSocket, udp,
  UnixSocket, UnixListener, UnixDatagram, unix,
  tcp, TcpSocket, TcpListener,
  adoptSocket, adoptRequests,
} from 'rt:net'
```

For `https:` and `wss:` use [`rt:http`](./http.md), which is the TLS-aware
superset. `rt:std` exports the `rt:http` versions.

## serve

```js
serve(config, handler)
```

Binds an HTTP/1.1 listener on the ring.

```js
const server = serve({ host: '127.0.0.1', port: 3000 }, (request) => {
  return new Response('hello\n', { headers: { 'content-type': 'text/plain' } })
})

console.log(server.port)
// ...
server.close()
```

### Config

| Key | Default | Meaning |
| --- | --- | --- |
| `host` | `'127.0.0.1'` | Bind address |
| `port` | `0` | Port; `0` binds an ephemeral port and `server.port` reports it |
| `backlog` | `1024` | Listen backlog |
| `reusePort` | `false` | `SO_REUSEPORT`: several runtimes join one accept group |
| `threads` | `1` | Spawn N worker runtimes, each with its own handler isolate |
| `unix` | — | Bind a Unix socket instead of TCP |
| `adopt` | — | Serve connections handed in over a channel (no listener) |
| `passTo` | — | Acceptor-only: hand connections to a worker channel |

`serve(3000, handler)` is shorthand for `serve({ port: 3000 }, handler)`.

### Handle

| Member | Meaning |
| --- | --- |
| `.port` | Bound port |
| `.connectionCount` | Signal |
| `.close()` | Stop listening |
| `.passConnection(connId, channel)` | Move a live connection to a worker |
| `.adopted(signal)` | Async iterator of adopted server sockets |

A handler may return a `Response`, a string, bytes, or a promise of one. A
thrown error becomes a 500, never a wedged loop.

### `threads: N`

Runs the module again in N workers, each binding its own `SO_REUSEPORT`
listener. The handler runs in parallel with no shared JS state. This is explicit:
it only happens when you ask.

## `router()`

Chainable routes; first match wins.

```js
import { serve, router, Response } from 'rt:std'

const routes = router()
  .get('/', () => new Response('home\n'))
  .get('/users/:id', (request, { params }) => Response.json({ id: params.id }))
  .post('/users', () => new Response(null, { status: 201 }))
  .mount('/assets', () => new Response('asset\n'))
  .host('*.example.com', () => new Response('wildcard\n'))
  .proxy('api.example.com', 'http://127.0.0.1:8080')
  .fallback(() => new Response('not found\n', { status: 404 }))

serve(3002, routes.handler)
```

| Method | Matches |
| --- | --- |
| `get/post/put/patch/delete/head(pattern, fn, { first }?)` | Method + exact path (`*` suffix = prefix) |
| `path(pattern, fn)` | Any method, exact path |
| `match(pattern, fn)` | Path pattern with `:params` (last `*` is greedy) |
| `mount(prefix, fn)` | Prefix, on a segment boundary |
| `host(pattern, fn)` | Host; supports `*.example.com` and `*` |
| `proxy(pattern, target, options)` | Host → upstream |
| `fallback(fn)` | No match |
| `remove(pattern)` / `unmount(pattern)` | Drop a route |
| `handler` | `(request) => Promise<Response>` for `serve` |

`mount` does not strip the prefix; read `request.url` in the handler.

A verb helper accepts `{ first: true }` to prepend the route. Temporary probes
use it so a host catch-all registered earlier cannot shadow the probe path.

## `Request`

```js
class Request {
  method                    // 'GET'
  url                       // absolute URL
  headers                   // Headers
  trailers                  // Headers (HTTP/2)
  body                      // ReadableStream | null
  bodyBytes                 // Uint8Array | null
  redirect                  // 'follow' | 'error' | 'manual'
  connId, serverId
  text(), json(), arrayBuffer(), bytes(), blob(), formData()
  clone()
  forward(channel, { signal })   // hand a parsed request to a worker
}
```

```js
const data = await request.json()
const form = await request.formData()
```

## `Response`

```js
import { Response } from 'rt:std'

new Response('hello')
new Response(bytes, { status: 201, headers: { 'x-id': '1' } })
Response.json({ ok: true })
Response.text('hello')
Response.redirect('/login', 303)
Response.error()
```

| Member | Meaning |
| --- | --- |
| `.status`, `.statusText`, `.ok` | Status accessors |
| `.headers` | `Headers` |
| `.body` | `ReadableStream` (streaming) |
| `.bodyBytes` | Buffered bytes when available |
| `.isStream` | `true` for a streamed body |
| `.file` | A `file()` body, or `null` |
| `.clone()`, `.text()`, `.json()`, `.bytes()`, `.arrayBuffer()`, `.blob()`, `.formData()` | Body helpers |

## `Headers`

The standard `Headers` surface: `get`, `set`, `append`, `delete`, `has`,
`entries`, `keys`, `values`, `forEach`.

## `file(path)`

Return a file as a response body without copying it through JS.

```js
import { file } from 'rt:std'

serve(3000, () => new Response(file('./index.html')))
```

## Streaming

A `Response` accepts a `ReadableStream`; a `Request` exposes one. Both HTTP/1.1
chunked bodies and HTTP/2 DATA streams are supported.

```js
serve(3000, () => {
  const body = new ReadableStream({
    pull(controller) {
      controller.enqueue(new TextEncoder().encode('tick\n'))
    },
  })
  return new Response(body)
})
```

See [the streaming guide](../guides/streaming.md) for backpressure and cancellation.

## sse

```js
sse(source)
```

An event-stream response fed by a signal.

```js
import { serve, signal, sse } from 'rt:std'

const clock = signal('')
setInterval(() => (clock.value = new Date().toISOString()), 1000)

serve(3000, () => sse(clock))
```

The native tick emits a frame only when the source's value changes — never once
per subscription.

## `ServerSentEvent`, `EventSource`

`ServerSentEvent.format(data, init)` builds a frame. `EventSource` is the client
side, for reading a stream.

## WebSocket

### Client

```js
import { WebSocket } from 'rt:std'

const ws = new WebSocket('wss://example.com/socket')
await ws.ready

await ws.send('hello')          // string → text, bytes → binary
const frame = await ws.recv()   // { type, data }
for await (const frame of ws.frames()) console.log(frame)
await ws.close(1000, 'bye')
```

| Member | Meaning |
| --- | --- |
| `.ready` | Promise resolving once the handshake completes |
| `.opened` | Signal (`false` → `true`) |
| `.message` | Signal holding the latest frame |
| `.send(data)`, `.ping(data)`, `.close(code, reason)` | Outbound |
| `.recv()`, `.frames()` | Inbound |

`ws://` uses `rt:net`; `wss://` uses the TLS path automatically.

### Server

```js
import { serve, upgrade } from 'rt:std'

serve(3000, (request) => {
  const socket = upgrade(request)
  if (socket === null) return new Response('expected websocket', { status: 426 })

  socket.accept()
  for (;;) {
    const frame = await socket.recv()
    if (frame.type === 'close') break
    await socket.send(frame.data)
  }
  return new Response(null, { status: 101 })
})
```

`upgrade(request)` returns `null` when the request is not a WebSocket upgrade.
`ServerWebSocket` exposes `accept`, `recv`, `send`, `ping`, `close`.

## `udp`

```js
import { udp } from 'rt:std'

const socket = await udp.bind({ host: '0.0.0.0', port: 9000 })
await socket.send('hello', { host: '127.0.0.1', port: 9001 })

for await (const [data, from] of socket) console.log(from, data)
```

`UdpSocket` also has `connect`, `recv`, `pass(channel)`, `close`. `udp.adopt`
serves a handed-in socket.

`recv()` (and the iterator built on it) is cancel-safe. The multishot receive op
is owned by the socket, not by the awaiting call: dropping the future at any
await leaves the op armed and watched, and the next `recv()` adopts it instead of
arming a second one. Datagrams already delivered are queued for the next call,
never stolen or dropped, and the op is cancelled only after its datagram has
been returned. One consequence for handoff: a socket cannot be passed while a
receive is still armed.

## `unix`

```js
import { unix } from 'rt:std'

const socket = await unix.connect({ path: '/run/user/1000/bus' })
// or: await unix.connect({ abstract: 'dbus-…' }) / await unix.connect('/tmp/sock')

await socket.sendmsg(bytes, [fd])
const { data, fds } = await socket.recvmsg({ timeout: 1000 })
await socket.close()
```

`unix.connect` opens a jsrex-owned Unix stream socket and connects it through
the reactor; no polling and no externally owned fd are needed. The address is a
path string, `{ path }`, or a Linux `{ abstract }` name.

| Member | Meaning |
| --- | --- |
| `.id`, `.fd` | Runtime socket id and raw OS descriptor (for `rt:os.waitAny`) |
| `sendmsg(data, fds = [], options?)` | Send bytes, attaching `fds` with `SCM_RIGHTS` on the first write; resolves the byte count |
| `recvmsg(options?)` | Await `{ data, fds }`; `data` is a zero-copy view, `fds` are caller-owned descriptors; resolves `null` at EOF |
| `peerCred()` | Resolve `{ pid, uid, gid }` from `SO_PEERCRED` |
| `peerAddress()` | Resolve `{ host, port }` for an IP peer, or `null` on a Unix stream |
| `setNoDelay(enable = true)` | Set `TCP_NODELAY` on a TCP stream |
| `close()` | Cancel a pending receive and close the socket |
| `closeFd(fd)` | Close a descriptor received from `recvmsg` (also `unix.closeFd`) |

Both `sendmsg` and `recvmsg` accept `{ timeout, signal }`. A timeout rejects
with `TimeoutError` and leaves the socket usable and unarmed; abort cancels a
pending receive. `recvmsg({ timeout: 0 })` checks without blocking, returns
`null` when no message is ready, and leaves no receive armed, so `waitAny` on
`.fd` still observes later arrivals. The receive buffer is a provided-buffer group with
the full `SCM_RIGHTS` control field, so stream data and descriptors arrive
together; descriptor passing is one-shot per operation and the kernel transport
(socket, sendmsg, recvmsg, HUP, cancel) stays in io_uring.

### `unix.listen(address, options?)` / `UnixListener`

```js
const listener = await unix.listen({ path: '/tmp/x.sock' }, { backlog: 128, mode: 0o600 })
const connection = await listener.accept({ timeout: 2000 })
```

The address is a path string, `{ path }`, or `{ abstract }`. Pass `{ fd }` (or
`unix.listen(fd)`) to adopt an already-listening inherited descriptor (socket
activation); the listener takes ownership and closes it on `close()`. Each
accepted connection is a `UnixSocket`:

| Member | Meaning |
| --- | --- |
| `.id`, `.fd`, `.path`, `.abstract` | Listener identity, descriptor and bound address |
| `accept({ timeout, signal }?)` | Await one `UnixSocket`; `timeout: 0` returns `null` when none is pending |
| `close()` | Cancel a pending accept and close the listener |

### `unix.dgram` / `UnixDatagram`

```js
const socket = await unix.dgram.bind({ path: '/tmp/notify.sock' }, { mode: 0o600, passCred: true })
await socket.send('READY=1', { path: '/run/systemd/notify' })
const { data, from, cred } = await socket.recv({ timeout: 1000 })
```

Bind on a path or abstract name (or adopt an inherited `{ fd }`). `send(data,
to, { timeout, signal }?)` sends to a destination address; `recv({ timeout,
signal }?)` resolves `{ data, from, cred }` where `from` is `{ path }` or
`{ abstract }` and `cred` is `{ pid, uid, gid }` when `passCred` enabled
`SO_PASSCRED` (otherwise `null`). `timeout: 0` checks without blocking and
returns `null` when empty. `close()` cancels receives and closes the socket.

## `tcp`

```js
const listener = await tcp.listen({ host: '127.0.0.1', port: 0, backlog: 1024 })
const socket = await listener.accept()
await socket.sendmsg('hello')
```

`tcp.listen(options)` binds a raw TCP stream listener (`host`, `port`, `backlog`,
`reusePort`, or `{ fd }` to adopt an inherited listener). It returns a
`TcpListener` with the same `accept` / `close` surface as `UnixListener`, whose
accepted sockets are `TcpSocket` instances (the same message, peer-cred,
peer-address, `setNoDelay`, close/cancel surface as `UnixSocket`). `socket.fd`
and `listener.fd` feed `rt:os.waitAny`.

`tcp.connect({ host, port, timeout, signal, noDelay })` (also
`tcp.connect(host, port, options)`) opens a connected `TcpSocket` over the
reactor's async connect; `host` defaults to `127.0.0.1` and hostnames resolve
through `rt-net`'s resolver. `timeout` bounds the connect (rejecting with
`TimeoutError`) and `signal` aborts it with `AbortError`. The returned socket
has the full stream surface: `sendmsg`, `recvmsg`, `peerCred`, `peerAddress`,
`setNoDelay`, `close`, `closeFd`, and per-call `{ timeout, signal }`.

```js
const client = await tcp.connect({ host: '127.0.0.1', port: listener.port, timeout: 1000 })
await client.sendmsg('hello')
const reply = await client.recvmsg({ timeout: 1000 })
await client.close()
```

```js
// A D-Bus-style transport loop over the socket
let pending = new Uint8Array(0)
for (;;) {
  const message = await socket.recvmsg({ timeout: 5000 })
  if (message === null) break
  pending = concat(pending, message.data.retain())
  socket.closeFd(message.fds[0])
}
```

## `proxy(target, options)`

Create a handler that forwards a request to an upstream base URL.

```js
const handler = proxy('http://127.0.0.1:8080', { strip: '/api' })
```

Hop-by-hop headers are removed; the body is copied by design (see the
[honest note](../../README.md)).

## Handoff

- `request.forward(channel, { signal })` sends a parsed request (including its
  connection) to a worker channel.
- `adoptRequests(channel)` yields the forwarded requests on the other side.
- `adoptSocket(channel, handler)` serves connections handed in by an acceptor.

These are the two explicit planes described in ADR-0007. There is no hidden
global and no replaying the module behind your back.

## Runtime plumbing

Three exports exist for the runtime loop, not for applications:

- `__dispatch` applies one drained native batch.
- `flushServers` flushes pending responses once per tick.
- `servers` is the live `Map` of started servers, used by the compile binder to
  reuse an existing listener instead of binding a second one.

`rt:net` installs `flushServers` as `globalThis.__flushNet` so the bootstrap loop
can reach it without importing the module.

## Notes

- Client WebSocket frames and client HTTP/2 DATA still copy; the server-side
  request path and `file()` are zero-copy.
- `fetch` follows redirects, decodes gzip/deflate, and streams the response body.
- `EventSource` reads complete lines from the incoming view and copies only a
  line split across chunks.
