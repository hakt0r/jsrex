// rt:net streamed request-body helpers — native request streams and body slots.

import { coreBridge } from './bridge.js'

const REQUEST_OPS = {
  http: {
    pull: 'op_http_request_pull',
    allState: 'op_http_request_all_state',
    take: 'op_http_request_take',
    cancel: 'op_http_request_cancel',
  },
  net: {
    pull: 'op_net_request_pull',
    cancel: 'op_net_request_cancel',
  },
}

const requestStreams = new Map()

const requestKey = (kind, server, id) => `${kind}:${server}:${id}`

// A pull is queued from a microtask, after the tick's flush already ran. Wake the
// loop so the next tick services it instead of waiting for the idle fallback.
const wakeLoop = () => {
  const core = coreBridge()
  if (core && typeof core.op === 'function') core.op('op_core_wake')
}

const noop = () => {}

/**
 * A `ReadableStream` over a streamed request body. Natively pulled at most once
 * per tick; the consumer's demand drives the reads (backpressure).
 */
export function requestBodyStream(kind, server, id, onPull) {
  const ops = REQUEST_OPS[kind]
  if (!ops) throw new Error(`rt:net: request body streaming is not available for ${kind}`)
  const record = {
    kind,
    server,
    id,
    controller: null,
    waiting: false,
    closed: false,
    notify: null,
    onPull,
  }
  requestStreams.set(requestKey(kind, server, id), record)
  const stream = new globalThis.ReadableStream({
    start(controller) {
      record.controller = controller
    },
    pull() {
      const pending = Promise.withResolvers()
      record.notify = pending.resolve
      record.waiting = true
      if (record.onPull) record.onPull()
      wakeLoop()
      return pending.promise
    },
    cancel() {
      cancelRequestStream(record)
    },
  })
  return withAsyncIterator(stream)
}

/**
 * Fulfil this tick's waiting request-body pulls. One native pull per stream per
 * tick, bounded natively to 64 KiB.
 */
export function flushRequestStreams(server, kind) {
  if (requestStreams.size === 0) return
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') return
  for (const record of [...requestStreams.values()]) {
    if (record.server !== server || record.kind !== kind) continue
    if (record.all) {
      pollAll(record, core)
      continue
    }
    if (!record.waiting || record.closed || !record.controller) continue
    record.waiting = false
    const reply = core.op(REQUEST_OPS[kind].pull, record.server, record.id)
    if (reply.cancelled) {
      failRequestStream(record)
      continue
    }
    if (reply.chunks.length === 0 && !reply.done) {
      record.waiting = true
      continue
    }
    for (const chunk of reply.chunks) record.controller.enqueue(asBytes(chunk))
    if (reply.done) closeRequestStream(record)
    settle(record)
  }
}

const asBytes = (chunk) => (chunk instanceof Uint8Array ? chunk : new Uint8Array(chunk))

// A whole request body that fit the server's body arena arrives as a view over
// registered arena memory (no V8-owned buffer per request). The slot lives until
// the view is collected; `release()` frees it eagerly.
const bodyReleases =
  typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry((token) => {
        const core = coreBridge()
        if (!core || typeof core.op !== 'function') return
        // A finalizer runs at GC time; a closed runtime must not throw here.
        try {
          core.op('op_http_request_body_release', token.server, token.slot)
        } catch (error) {
          noop()
        }
      })
    : null

const releaseBodySlot = (server, slot) => {
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') return
  try {
    core.op('op_http_request_body_release', server, slot)
  } catch (error) {
    noop()
  }
}

const ownBodyView = (server, taken) => {
  const bytes = taken.bytes ?? new Uint8Array(0)
  if (taken.slot === undefined) return bytes
  const token = { server, slot: taken.slot }
  let released = false
  bytes.release = () => {
    if (released) return
    released = true
    bodyReleases?.unregister(bytes)
    releaseBodySlot(server, token.slot)
  }
  bodyReleases?.register(bytes, token, bytes)
  return bytes
}

// A buffered body aliases the receive arena (borrowed, valid this tick). Copy it
// into the server's body arena so the whole-body read hands JS an arena view
// instead of allocating a V8-owned buffer. `null` when there is nothing to move
// (or no slot was free), and the caller falls back to its own copy.
export function ownRequestBodyBytes(kind, server, conn, body) {
  if (kind !== 'http') return null
  if (!(body instanceof Uint8Array) || body._owned === true) return null
  const core = coreBridge()
  if (!core || typeof core.op !== 'function' || typeof core.refOf !== 'function') return null
  const ref = core.refOf(body)
  if (!ref) return null
  const shared = core.op('op_http_request_body_own', server, conn, ref.arena, ref.offset, ref.len)
  return shared && shared.bytes ? ownBodyView(server, shared) : null
}

/**
 * Ask for the whole request body once. Resolves to the finished body (moved out
 * of the native buffer in one piece), or `null` when the body was cancelled.
 */
export function requestAllBytes(kind, server, id) {
  const ops = REQUEST_OPS[kind]
  if (!ops || !ops.allState) return null
  const pending = Promise.withResolvers()
  const key = requestKey(kind, server, id)
  requestStreams.set(key, {
    kind,
    server,
    id,
    all: true,
    closed: false,
    buffered: 0,
    controller: null,
    onPull: null,
    notify: (bytes) => {
      requestStreams.delete(key)
      pending.resolve(bytes == null ? null : asBytes(bytes))
    },
  })
  wakeLoop()
  return pending.promise
}

const pollAll = (record, core) => {
  if (record.closed) return
  const ops = REQUEST_OPS[record.kind]
  const reply = core.op(ops.allState, record.server, record.id)
  if (reply.cancelled) {
    record.closed = true
    record.notify(null)
    return
  }
  if (reply.done) {
    record.closed = true
    record.notify(ownBodyView(record.server, core.op(ops.take, record.server, record.id)))
    return
  }
  // Only keep ticking while the native buffer actually grew; otherwise the next
  // receive completion is what wakes the loop.
  const grew = reply.buffered > record.buffered
  record.buffered = reply.buffered
  if (grew) wakeLoop()
}

const settle = (record) => {
  const notify = record.notify
  record.notify = null
  if (notify) notify()
}

const closeRequestStream = (record) => {
  if (record.closed) return
  record.closed = true
  requestStreams.delete(requestKey(record.kind, record.server, record.id))
  record.controller?.close()
  settle(record)
}

const failRequestStream = (record) => {
  if (record.closed) return
  record.closed = true
  requestStreams.delete(requestKey(record.kind, record.server, record.id))
  record.controller?.error(new TypeError('rt:http: request body was cancelled or the connection closed'))
  settle(record)
}

const cancelRequestStream = (record) => {
  if (record.closed) return
  record.closed = true
  requestStreams.delete(requestKey(record.kind, record.server, record.id))
  settle(record)
  coreBridge().op(REQUEST_OPS[record.kind].cancel, record.server, record.id)
}

/** Drop this request body's JS record; the answer already frees it natively. */
export function releaseRequestBodyStream(kind, server, id) {
  if (id == null) return
  const record = requestStreams.get(requestKey(kind, server, id))
  if (record !== undefined) closeRequestStream(record)
}

/** Cancel this request body both natively and in JS (unanswered request). */
export function cancelRequestBodyStream(kind, server, id) {
  if (id == null || REQUEST_OPS[kind] === undefined) return
  const record = requestStreams.get(requestKey(kind, server, id))
  if (record !== undefined) return cancelRequestStream(record)
  const core = coreBridge()
  if (core && typeof core.op === 'function') core.op(REQUEST_OPS[kind].cancel, server, id)
}

/** Attach `Symbol.asyncIterator` so `for await (const chunk of body)` works. */
export function withAsyncIterator(stream) {
  stream[globalThis.Symbol.asyncIterator] = async function* () {
    const reader = this.getReader()
    for (;;) {
      const { value, done } = await reader.read()
      if (done) return
      yield value
    }
  }
  return stream
}
