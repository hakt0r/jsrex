// rt:net SSE — mark a response as an event stream fed by a signal/source.

import { effect } from '../signals.js'
import { coreBridge, OPS } from './bridge.js'
import { Response } from './response.js'

const noop = () => {}

// One native SSE cell per source signal, created on first use. The effect below
// mirrors the signal's value into that cell; the *native* tick reads the cell and
// emits a frame only when it moved, so frames ride the batch rule rather than a
// per-subscription callback.
const sseCells = new WeakMap()

/** Resolve `source` to the native cell that drives its SSE stream, or null. */
function sseCellFor(source) {
  if (source && typeof source === 'object' && typeof source.cellId === 'number') {
    return source.cellId
  }
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') return null
  let cell = sseCells.get(source)
  if (cell == null) {
    cell = core.op(OPS.sseNew)
    sseCells.set(source, cell)
    effect(() => {
      const value = source.value
      try {
        core.op(OPS.sse, cell, value == null ? '' : String(value))
      } catch (error) {
        noop()
      }
    })
  }
  return cell
}

/**
 * Mark a response as an event stream fed by `source`.
 *
 * `source` is a signal or any native-backed source (one carrying a `cellId`).
 * rt-core resolves it to the native cell that drives the stream; each tick the
 * server emits a frame whenever the source's value moves — never once per
 * subscription.
 */
export function sse(source, init = {}) {
  const response = new Response(null, {
    status: 200,
    headers: {
      'content-type': 'text/event-stream',
      'cache-control': 'no-cache',
      connection: 'keep-alive',
      ...(init.headers ?? {}),
    },
  })
  response.sseSource = source
  response.sseCell = sseCellFor(source)
  return response
}
