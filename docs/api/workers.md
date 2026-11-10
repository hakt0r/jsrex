# `rt:workers` — worker threads

A worker is another jsrex runtime on its own OS thread. Messages arrive as
signals, not callbacks, and land in the parent's tick with every other update.

```js
import {
  Worker, parentPort, isWorker,
  shareBuffer, openSharedBuffer,
  RUNNING, TERMINATED,
} from 'rt:workers'
```

## `Worker`

```js
const worker = new Worker('./worker.js', { name: 'indexer' })

worker.postMessage({ job: 1 })

worker.messages.subscribe((batch) => {
  for (const message of batch) console.log(message)
})
```

### Constructor

```js
new Worker(specifier, { name, importMap, signal } = {})
```

- `specifier` — a module URL or `rt:` specifier.
- `name` — a label for diagnostics.
- `importMap` — path to an import map for the worker's loader.
- `signal` — an `AbortSignal`; aborting terminates the worker.

### Members

| Member | Meaning |
| --- | --- |
| `.id` | Native worker id |
| `.state` | Signal holding `RUNNING` or `TERMINATED` |
| `.messages` | Signal holding the messages that arrived on the latest tick |
| `.terminated` | `true` once termination is observed |
| `.postMessage(value)` | Send one message |
| `.terminate()` | Stop without waiting |
| `.shutdown()` | Stop and await a clean exit |

Because a live worker is work for the parent's loop, the process stays alive
until it terminates.

## `parentPort`

The in-worker surface.

```js
// worker.js
import { parentPort } from 'rt:workers'

parentPort.messages.subscribe((batch) => {
  for (const job of batch) parentPort.postMessage({ done: job })
})
```

| Member | Meaning |
| --- | --- |
| `.postMessage(value)` | Send to the parent |
| `.messages` | Signal holding messages from the parent |

## `shareBuffer(key, buffer)` / `openSharedBuffer(key)`

Publish and open a `SharedArrayBuffer` across every runtime in the process.

```js
// parent
const shared = new SharedArrayBuffer(1024)
shareBuffer('app:counter', shared)

// any runtime (including a worker)
const view = new Int32Array(openSharedBuffer('app:counter'))
Atomics.add(view, 0, 1)
```

`Atomics` makes writes visible with no copy and no message channel.
`openSharedBuffer` throws when nothing is published under `key` yet.

## `isWorker()`

`true` inside a worker runtime. Useful for a module that serves both roles:

```js
if (isWorker()) startWorkerLoop()
else new Worker(import.meta.url)
```

## Notes

- A JS closure cannot cross isolates, so a worker always starts from a module
  specifier. `serve({ threads: N })` uses exactly this mechanism.
- Shared signals (`sharedSignal`) are the low-frequency, named counterpart to a
  `SharedArrayBuffer`; use the buffer for hot counters and the signal for state
  that effects should observe.
- Socket and fd handoff to workers is documented in
  [`contracts.md`](../../contracts.md) and [ADR-0007](../internals/decisions.md).
