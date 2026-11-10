// rt:http SSE — mark a response as an event stream fed by a signal/source.

import { effect } from '../signals.js'
import { Response } from '../net.js'
import { coreBridge, OPS } from './bridge.js'

const noop = () => {}

const sseCells = new WeakMap()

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

/** Mark a response as an event stream fed by `source` (see `rt:net`'s `sse`). */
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
