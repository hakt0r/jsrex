// rt:signals — the frozen signal surface (contracts.md §3).
//
// Thin re-export of the vendored @preact/signals-core, plus `sharedSignal`. The
// batch-per-drain scheduler wraps *around* the primitives; the primitives
// themselves are unmodified.
//
//   import { signal, computed, effect, batch, sharedSignal } from 'rt:signals'
//
// The loader maps `rt:signals` to this file (rt-core::module_path).

import { Signal } from '../../vendor/signals-core/signals-core.mjs'

export { batch, computed, effect, signal } from '../../vendor/signals-core/signals-core.mjs'

// The original `Signal.prototype.value` accessor. A shared signal shadows it with
// its own getter/setter so a write reaches the process-wide registry, while the
// getter still runs preact's dependency tracking and the setter its flush.
const SIGNAL_VALUE = Object.getOwnPropertyDescriptor(Signal.prototype, 'value')

// One signal per name per runtime, so a repeated `sharedSignal(name)` returns the
// same object and the cell's tick binding is never clobbered.
const shared_signals = new Map()

const op = (name, ...args) => globalThis.core.op(name, ...args)

const to_bytes = (value) => {
  if (value instanceof Uint8Array) return value
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  return new Uint8Array(0)
}

const scalar_codec = (bool) => ({
  coerce: (value) => (bool ? Boolean(value) : Number(value)),
  open: (name, initial) => op('op_sig_shared_open', name, Number(initial), bool),
  write: (name, value) => op('op_sig_shared_write', name, Number(value), bool),
})

const bytes_codec = {
  coerce: to_bytes,
  open: (name, initial) => op('op_sig_shared_open_bytes', name, to_bytes(initial)),
  write: (name, value) => op('op_sig_shared_write_bytes', name, to_bytes(value)),
}

const codec_for = (value) => (value instanceof Uint8Array ? bytes_codec : scalar_codec(typeof value === 'boolean'))

/** Deliver a shared update into the signal *without* echoing back to the registry. */
const delivery = (sig, codec) => ({
  set value(value) {
    SIGNAL_VALUE.set.call(sig, codec.coerce(value))
  },
})

const shadow_value = (sig, name, codec) => {
  Object.defineProperty(sig, 'value', {
    configurable: true,
    get() {
      return SIGNAL_VALUE.get.call(this)
    },
    set(value) {
      const next = codec.coerce(value)
      if (next === sig.peek()) return
      codec.write(name, next)
      SIGNAL_VALUE.set.call(this, next)
    },
  })
}

/**
 * A signal shared across every worker runtime of this process.
 *
 * The same `name` yields the same cell everywhere: a write in one runtime is
 * observed by a `computed`/`effect` in another on its next tick, inside one
 * batch (CONTRACTS §4). `initial` seeds the cell and fixes its kind — `true` or
 * `false` for a boolean signal, a `Uint8Array` for a bytes signal, anything else
 * for a number; a later opener adopts the existing kind and ignores `initial`.
 * A bytes value is serialized once into the shared segment, and each subscriber
 * receives a `Uint8Array` view over it on its tick.
 */
export function sharedSignal(name, initial = 0) {
  const key = String(name)
  const existing = shared_signals.get(key)
  if (existing !== undefined) return existing
  const seed = initial instanceof Uint8Array || initial instanceof ArrayBuffer
  const cell = (seed ? bytes_codec : scalar_codec(typeof initial === 'boolean')).open(key, initial)
  const current = op('op_sig_cell_fetch', cell)
  const codec = codec_for(current)
  const sig = new Signal(current)
  shadow_value(sig, key, codec)
  globalThis.__registerCell(cell, delivery(sig, codec), true)
  shared_signals.set(key, sig)
  return sig
}
