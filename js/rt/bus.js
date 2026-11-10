// rt:bus — the zero-copy message bus.
//
//   import { publish, subscribe, unsubscribe, stats } from 'rt:bus'
//
// A publish copies the payload **once** into a shared-memory segment that every
// joined process maps; each subscriber's runtime receives a `Uint8Array` view
// over that slot, so fan-out costs no copy. Arrivals land on the tick (`__flushBus`), inside the same
// `batch()` as every other native source (contracts.md §4).
//
// A view is valid until the next tick; copy it to keep it. A payload that does
// not fit one slot is rejected, never split. Publishing returns the number of
// subscribers reached (`0` when nobody is listening).
//
// The loader maps `rt:bus` to this file (rt-core::module_path).

import { signal } from './signals.js'

const MAX_PAYLOAD = 1_048_576
const encoder = new TextEncoder()

const op = (name, ...args) => globalThis.core.op(name, ...args)

let arena = null
let joined = false
const subscriptions = new Map()

const to_bytes = (value) => {
  if (value instanceof Uint8Array) return value
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  if (typeof SharedArrayBuffer !== 'undefined' && value instanceof SharedArrayBuffer) return new Uint8Array(value)
  return encoder.encode(String(value))
}

const join = () => {
  if (joined) return
  arena = arena ?? op('op_bus_open', '')
  op('op_bus_join')
  joined = true
}

// A subscriber keeps the loop alive from the native side: a member with topics is
// never idle, and `op_core_wait` re-checks its inbox each reactor slice.
const listen = () => {
  globalThis.__flushBus = drain
}

const leave = () => {
  if (!joined) return
  joined = false
  op('op_bus_leave')
  if (globalThis.__flushBus === drain) delete globalThis.__flushBus
}

// One drain per tick: group this tick's frames by topic and publish them as a
// fresh batch per signal. An empty tick stays silent so effects do not wake.
function drain() {
  if (subscriptions.size === 0) return
  const arrivals = op('op_bus_drain')
  if (arrivals.length === 0) return
  const batches = new Map()
  for (const [topic, offset, len] of arrivals) {
    const views = batches.get(topic) ?? []
    views.push(new Uint8Array(arena, offset, len))
    batches.set(topic, views)
  }
  for (const [topic, views] of batches) {
    const entry = subscriptions.get(topic)
    if (entry) entry.signal.value = views
  }
}

/** Publish `payload` (bytes, an `ArrayBuffer`, or a string) on `topic`. */
export function publish(topic, payload) {
  join()
  const bytes = to_bytes(payload)
  if (bytes.byteLength > MAX_PAYLOAD) throw new RangeError(`rt:bus: payload exceeds the ${MAX_PAYLOAD}-byte frame`)
  return op('op_bus_publish', String(topic), bytes)
}

/**
 * A signal whose value is this tick's arrivals on `topic`: `Uint8Array` views
 * into the bus arena, valid until the next tick. Repeated calls for one topic
 * share the signal; pair each with {@link unsubscribe}.
 */
export function subscribe(topic) {
  join()
  const name = String(topic)
  const existing = subscriptions.get(name)
  if (existing) {
    existing.count += 1
    return existing.signal
  }
  if (subscriptions.size === 0) listen()
  op('op_bus_subscribe', name)
  const entry = { count: 1, signal: signal([]) }
  subscriptions.set(name, entry)
  return entry.signal
}

/** Drop one subscription to `topic`; the last one leaves the bus. */
export function unsubscribe(topic) {
  const name = String(topic)
  const entry = subscriptions.get(name)
  if (!entry) return false
  entry.count -= 1
  if (entry.count > 0) return true
  subscriptions.delete(name)
  op('op_bus_unsubscribe', name)
  if (subscriptions.size === 0) leave()
  return true
}

/** Leave the bus entirely, releasing every frame this runtime still holds. */
export function close() {
  subscriptions.clear()
  leave()
}

/** `{ published, dropped, freeBlocks, maxPayload }` for the whole segment. */
export function stats() {
  const [published, dropped, freeBlocks] = op('op_bus_stats')
  return { published, dropped, freeBlocks, maxPayload: MAX_PAYLOAD }
}

/**
 * The arena as a `SharedArrayBuffer`. Every view `subscribe` yields is a range of
 * it, so `view.buffer === busArena()`.
 */
export function busArena() {
  join()
  return arena
}
