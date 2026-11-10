# `rt:signals` — reactive primitives

The primitives come from a vendored `@preact/signals-core`; the runtime wraps
them with its batch-per-drain scheduler but does not modify them.

```js
import { signal, computed, effect, batch, sharedSignal } from 'rt:signals'
```

## `signal(initial)`

Creates a writable signal.

```js
const count = signal(0)
count.value            // 0
count.value = 1        // notifies subscribers
count.peek()           // 1 — read without subscribing
count.subscribe((v) => console.log(v)) // returns unsubscribe
```

| Member | Meaning |
| --- | --- |
| `.value` | Read (subscribes the current effect) or write |
| `.peek()` | Read without subscribing |
| `.subscribe(fn)` | Call `fn(value)` on every change; returns an unsubscribe function |

Signals returned by the runtime (`fileSignal`, `timeSignal`, `Cell.cv`, …) also
carry:

| Member | Meaning |
| --- | --- |
| `.cellId` | The native cell this signal mirrors (non-enumerable) |
| `.dispose()` | Drop the native watch and the scheduler binding |

## `computed(fn)`

A lazy derived signal. It does not run until something reads it, and it caches
until a dependency changes.

```js
const count = signal(1)
const doubled = computed(() => count.value * 2)
doubled.value   // 2
count.value = 3
doubled.value   // 6
```

## `effect(fn)`

Runs `fn` now and re-runs it whenever a signal read inside it changes. Returns a
disposer.

```js
const stop = effect(() => console.log('count:', count.value))
stop()
```

Every native watcher is delivered to effects once per tick, inside one `batch()`
— not once per kernel event.

## `batch(fn)`

Groups writes so effects run once at the end.

```js
batch(() => {
  first.value = 1
  second.value = 2
})   // dependent effects run once, not twice
```

The runtime already wraps one completion-queue drain in one `batch()`; use
`batch()` when *your* code performs several writes together.

## `sharedSignal(name, initial = 0)`

A signal shared across every worker runtime in the process.

```js
// in any runtime
const mode = sharedSignal('app:mode', 'idle')
mode.value = 'busy'   // observed by a computed/effect in every other runtime
```

- The first caller seeds the cell and fixes its kind: `true`/`false` for a
  boolean, a `Uint8Array` for a bytes signal, anything else for a number.
- A later opener with the same name adopts the existing kind and ignores
  `initial`.
- A write goes through the process registry; each subscriber receives the new
  value on its next tick.
- A bytes value lives once in the bus segment; each subscriber's signal carries a
  `Uint8Array` view over that memory, valid until the name is rewritten.

Because the name is process-scoped, choose a namespace (`app:…`, `worker:…`) to
avoid collisions.

## Notes

- Derived state is lazy: a `computed` nothing watches never runs.
- `effect` runs inside the runtime's effect flush; do not block it with
  synchronous I/O.
- These are ordinary signals. There is no special import path for the native
  ones — the difference is the `.cellId`/`.dispose()` pair added by the source.
