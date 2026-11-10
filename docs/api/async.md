# `rt:async` — structured concurrency

```js
import { join, waitGroup, semaphore, scope, Scope } from 'rt:async'
```

Pure JS, engine-free. The native fast path lives behind `op_async_*`; these
functions are the reference semantics.

## join

```js
join(tasks, { signal } = {})
```

Awaits every task and resolves with results in input order. Rejects with the
first error.

```js
const [a, b, c] = await join([fetchJson('/a'), fetchJson('/b'), fetchJson('/c')])
```

Aborting `signal` rejects the join and stops waiting. Mirrors Rust's `join_all`.

## `waitGroup()`

Go's `sync.WaitGroup`.

```js
const wg = waitGroup()
for (const url of urls) {
  wg.add()
  fetch(url).finally(() => wg.done())
}
await wg.wait()
```

| Member | Meaning |
| --- | --- |
| `add(n = 1)` | Raise the counter (non-negative integer) |
| `done()` | Lower it; throws on a zero counter |
| `wait()` | Resolve once the counter reaches zero |
| `count` | Current value |

## semaphore

```js
semaphore(capacity)
```

A weighted, FIFO, cancellable counting semaphore.

```js
const limit = semaphore(8)

const release = await limit.acquire()
try {
  await work()
} finally {
  release()
}

const releaseOne = await limit.acquire(3)   // weight 3 of 8
```

| Member | Meaning |
| --- | --- |
| `acquire(weight = 1, { signal } = {})` | Resolves with a `release` function |
| `tryAcquire(weight = 1)` | A release function or `null`; never queues |
| `available` | Free permits |

Acquisitions are fair: a request that does not fit holds the queue, so a large
acquisition cannot be starved by a stream of small ones. `signal` cancels a
queued acquisition.

## `scope(signal, fn)`

Runs `fn` inside a scope tied to an `AbortSignal`, then disposes everything
registered inside it.

```js
import { scope } from 'rt:async'
import { fileSignal } from 'rt:io'

const stop = new AbortController()
const result = await scope(stop.signal, async (s) => {
  const config = fileSignal('./config.json')   // auto-tracked (created sync)
  await load(config.value)
  s.track(() => cleanup())                     // created after an await: track explicitly
  return config
})
// scope has ended: config is disposed
```

- Disposers run last-in-first-out.
- Ending the scope aborts the linked signal, so `join(..., { signal })` and any
  other work observing it stop too.
- An async body's scope ends when the promise settles.
- `s.child()` creates a cascading child scope.

## `Scope`

Use the class directly when you want to own the lifecycle:

```js
const s = new Scope(signal)
const untrack = s.track(() => closeThing())
untrack()       // remove without running
s.dispose()     // run every disposer
s.disposed      // boolean
```

## Notes

- Synchronous resource constructors (`fileSignal`, `timeSignal`, `envSignal`, …)
  register themselves automatically when called while the scope body runs
  synchronously. Anything created after an `await` must be passed to `track`.
- There is no `EventEmitter`; a cancellation is an `AbortSignal`, and an
  observable value is a signal.
