# `rt:bus` — zero-copy message bus

A publish/subscribe bus for raw bytes backed by one POSIX shared-memory segment.
A publish copies the payload **once** into the segment; every subscriber
receives a `Uint8Array` view over that same memory, so fan-out costs no copy.

```js
import { publish, subscribe, unsubscribe, close, stats, busArena } from 'rt:bus'
```

Any runtime or process on the same host that joins the same bus sees the same
segment. The payload is bytes only: the bus never serializes JavaScript objects.

## `publish(topic, payload)`

Publishes `payload` on `topic` and returns the number of subscribers reached,
or `0` when nobody is listening or the frame was dropped.

```js
const reached = publish('job:new', '{"id":7}')
publish('job:new', new Uint8Array([1, 2, 3]))
```

Accepted payloads are a `Uint8Array`, any `ArrayBufferView`, an `ArrayBuffer`, a
`SharedArrayBuffer`, or a string (encoded as UTF-8).

A payload may be up to 1 MiB (`MAX_PAYLOAD`). A larger payload throws a
`RangeError` before anything is queued; frames are never split.

Delivery is not immediate. Arrivals land on the runtime tick, inside the same
`batch()` as every other native source, and reach every subscriber on the topic
including the runtime that published.

## `subscribe(topic)`

Returns a signal whose `.value` is an array of `Uint8Array` views for the current
tick.

```js
const frames = subscribe('job:new')

frames.subscribe((arrivals) => {
  for (const bytes of arrivals) {
    console.log(new TextDecoder().decode(bytes))
  }
})
```

- A view is valid until the next tick. Copy it if you need to keep it.
- An empty tick leaves the signal untouched, so effects do not wake for nothing.
- Repeated calls for one topic share the same signal; each call must be paired
  with one `unsubscribe`.
- A subscription keeps the loop alive: the runtime is never idle while it has a
  topic, and its wait re-checks the inbox each reactor slice, so an arrival is
  drained on the next tick with no JS timer.

## `unsubscribe(topic)`

Drops one subscription to `topic` and returns `true`. The last subscription
leaves the bus and lets the loop go idle. Returns `false` when the topic was not
subscribed.

```js
unsubscribe('job:new')
```

## `close()`

Leaves the bus entirely, releasing every frame this runtime still holds.

```js
close()
```

## `stats()`

Returns process-wide counters for the whole segment.

```js
const { published, dropped, freeBlocks, maxPayload } = stats()
```

| Field | Meaning |
| --- | --- |
| `published` | Frames published into the segment |
| `dropped` | Frames that found no free block |
| `freeBlocks` | Frame slots still available |
| `maxPayload` | Largest accepted payload in bytes (`MAX_PAYLOAD`, 1 MiB) |

## `busArena()`

The segment as a `SharedArrayBuffer`. Every view `subscribe` yields is a range of
it, so `view.buffer === busArena()` for every arrival.

```js
const arena = busArena()
const frames = subscribe('job:new')
// once an arrival lands: frames.value[0].buffer === arena
```

## Bus naming

The bus is chosen once per process, when the runtime first publishes or
subscribes. The segment name is fixed at that point and cannot be changed later.

- An empty name uses the `JSREX_BUS` environment variable, else `default`.
- Every process on the host with the same effective UID and the same bus name
  maps the same segment.

Use a distinct name to isolate unrelated workloads:

```sh
JSREX_BUS=app:events jsrex run worker.js
```

## Robustness

The segment's lock is process-shared and robust. A process that crashes while
holding it does not wedge the bus, and the frames that process still held are
released when its members are reaped.

## Limits

| Limit | Value |
| --- | --- |
| Payload size | 1 MiB (`MAX_PAYLOAD`) |
| Topic name | 1 to 48 bytes |
| Concurrent topics per segment | 256 (`MAX_TOPICS`) |
| Member slots per segment | 64 |

A topic slot is held while any member subscribes to the name or a queued frame
still names it; it returns to the pool as soon as it is idle. A long-lived
process may therefore use any number of topic names over its lifetime — only
256 *at once* is refused, and `subscribe` then throws
`'all 256 topic slots are in use'`.

There is no topic hierarchy and no wildcard subscription; pass the topic you
mean.

## Notes

- One publish, one copy; fan-out is views. That is the whole point.
- The bus carries messages, not files: keep payloads small and framed.
- Publishing does not single out a sender — every subscriber on the topic,
  including the publisher's own runtime, receives the arrival.
