# `rt:pubsub` — WebSocket query/response and topic fan-out

A tiny protocol for a live app socket: request/response queries plus server-side
topics that fan out to every subscribed connection. It is transport-agnostic:
hand it a server `WebSocket` from `upgrade()` and it drives the frame loop.

```js
import { upgrade } from 'rt:std'
import { createPubSub } from 'rt:pubsub'

const bus = createPubSub({ label: 'app', version: 1 })

bus.register({
  'users.get': ({ params }) => users.get(params.id),
})

bus.setSubscriptionGuard((socket, topic) => socket.access?.viewer === true)
bus.setTopicHooks({
  start: (topic) => sampler.watch(topic),
  stop: (topic) => sampler.unwatch(topic),
})

serve({ port: 3000 }, (request) => {
  const socket = upgrade(request)
  if (socket === null) return new Response('upgrade required\n', { status: 400 })
  queueMicrotask(() => bus.serveSocket(socket))
  return socket.response
})
```

This is **not** [`rt:bus`](./bus.md). `rt:bus` moves raw bytes between runtimes
through one shared arena; `rt:pubsub` is a JSON protocol over a WebSocket for one
app. Use it for live dashboards, chat, or admin consoles.

## `createPubSub(options)`

```js
const bus = createPubSub({ label: 'security', version: 1 })
```

| Option | Meaning | Default |
| --- | --- | --- |
| `label` | Prefix for subscriber/hook logs | `'pubsub'` |
| `version` | `version` field in the `hello` frame | `1` |

Every call returns an independent hub, so two apps in one process never share
topics or queries.

### Wire contract

| Direction | Frame |
| --- | --- |
| client → server | `{ type: 'query', id, method, params }` |
| server → client | `{ type: 'response', id, result }` |
| server → client | `{ type: 'response', id, error }` |
| client → server | `{ type: 'query', id, method: 'subscribe', params: { topic } }` |
| client → server | `{ type: 'query', id, method: 'unsubscribe', params: { topic } }` |
| server → client | `{ type: 'sub:event', topic, data }` |
| server → client | `{ type: 'hello', version }` on connect |

`ping` is a built-in query returning `{ ok: true }`; register your own to
override it.

## `register(table)`

Adds query handlers as `method -> async ({ socket, method, id, params }) => result`.
A thrown error becomes `{ type: 'response', id, error: message }`. An unknown
method answers `unknown method: <name>`.

```js
bus.register({
  'fleet.get': async ({ socket }) => {
    require_access(socket)
    return live.state()
  },
})
```

## `publish(topic, data)` and `subscribe(topic, callback)`

`publish` calls every callback subscribed to `topic` and returns the number
reached (`0` when nobody is listening). `subscribe` returns a dispose function.

```js
const off = bus.subscribe('fleet', (data) => render(data))
bus.publish('fleet', { at: Date.now(), nodes: [] })
off()
```

A callback that throws is logged and does not stop the fan-out.

## `subscriberCount(topic)`

The number of live callbacks on a topic. Use it to start expensive sampling only
while someone listens.

```js
const idle = bus.subscriberCount('fleet') === 0
```

## `setSubscriptionGuard(fn)`

Decides whether a socket may subscribe. It may be synchronous or async; a
non-`true` result refuses the topic with `forbidden topic`, and a thrown error
becomes the query error.

```js
bus.setSubscriptionGuard(async (socket, topic) => {
  if (!socket.access) return false
  return topic_allowed(topic, socket.access)
})
```

## `setTopicHooks({ start, stop })`

`start(topic)` runs when the first subscriber joins a topic; `stop(topic)` runs
when the last one leaves. Hooks may return a promise; failures are logged and do
not break the subscription.

```js
bus.setTopicHooks({
  start: (topic) => live.kick(),
  stop: (topic) => live.stop(),
})
```

## `serveSocket(socket)`

Sends the `hello` frame, parses text frames with `handle`, and releases every
subscription the socket owns when it closes. The caller owns `socket.access` and
any other connection state.

```js
const socket = upgrade(request)
queueMicrotask(() => bus.serveSocket(socket))
return socket.response
```

## `handle(socket, raw)`

Parses one text frame and dispatches a `query`. `serveSocket` calls it; use it
directly only when you drive the frame loop yourself.

## `send(socket, message)`

Serializes and sends one message, ignoring a closed socket and logging a failed
send.

## Notes

- One socket, one `incoming_subs` registry; `serveSocket` clears it in `finally`.
- Publishing does not single out the sender; every subscriber on the topic
  receives the event.
- The browser-side counterpart is a plain ES module (no `rt:` specifier needed
  in a browser). Keep it in the app's shared client tree.
