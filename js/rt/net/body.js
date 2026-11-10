// rt:net body helpers — normalize and classify response/request bodies, and
// adapt a native body stream into a `ReadableStream`.

import { coreBridge } from './bridge.js'
import { encodeUtf8 } from './utf8.js'

const BODY_HINTS = {
  Blob: 'pass bytes via new Uint8Array(await blob.arrayBuffer())',
  File: 'pass bytes via new Uint8Array(await file.arrayBuffer())',
  FormData: 'serialize the fields to bytes first',
  URLSearchParams: 'pass encodeUtf8(params.toString())',
}


const STREAM_OPS = {
  http: {
    open: 'op_http_stream_open',
    credit: 'op_http_stream_credit',
    write: 'op_http_stream_write',
    cancel: 'op_http_stream_cancel',
  },
  net: {
    open: 'op_net_stream_open',
    credit: 'op_net_stream_credit',
    write: 'op_net_stream_write',
    cancel: 'op_net_stream_cancel',
  },
}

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

/**
 * How long a response body may sit with no downstream credit before it is
 * cancelled. A peer that keeps the connection open but never reads would
 * otherwise pin the upstream body (and its watched receive op) forever.
 */
const STREAM_STALL_MS = 60_000

const streams = new Map()
const requestStreams = new Map()
// Native response bodies handed to JS but not yet fully read. A body nobody
// pulls (a proxied HEAD/204/304, a Response dropped before its body is read)
// must be cancelled, not left to the GC: its watched receive op keeps parking
// payload in the provided-buffer ring until recv reports `-ENOBUFS`.
const responseBodies = new Set()
const EMPTY = new Uint8Array(0)

// An abandoned response body (a `Response` dropped without reading it) must give
// its native driver back. The driver owns a watched receive op; if it is never
// cancelled, the op stays watched and every payload it delivers is parked in the
// provided-buffer ring until recv reports `-ENOBUFS` on every connection.
const streamReleases =
  typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry((release) => release())
    : null

const requestKey = (kind, server, id) => `${kind}:${server}:${id}`

// A pull is queued from a microtask, after the tick's flush already ran. Wake the
// loop so the next tick services it instead of waiting for the idle fallback.
const wakeLoop = () => {
  const core = coreBridge()
  if (core && typeof core.op === 'function') core.op('op_core_wake')
}

const opFor = (record, name) => STREAM_OPS[record.kind][name]

const chunkBytes = (value) => (value == null ? EMPTY : bodyToBytes(value))

/**
 * Register `stream` as a response body and return its single-use native id.
 * `kind` selects the transport (`'http'` for rt:http, `'net'` for rt:net).
 */
export function openStream(stream, kind, server, conn, signal) {
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') throw streamBridgeError()
  const args = kind === 'http' ? [server] : [server, conn]
  const record = {
    kind,
    server,
    conn,
    id: core.op(STREAM_OPS[kind].open, ...args),
    reader: stream.getReader(),
    pending: null,
    raw: null,
    done: false,
    reading: false,
    closed: false,
    signal: null,
    onAbort: null,
    blockedSince: null,
  }
  streams.set(record.id, record)
  attachAbort(record, signal)
  return record.id
}

const attachAbort = (record, signal) => {
  if (!signal) return
  record.signal = signal
  record.onAbort = () => cancelStream(record)
  signal.addEventListener('abort', record.onAbort, { once: true })
}

const detachAbort = (record) => {
  if (record.signal === null) return
  record.signal.removeEventListener('abort', record.onAbort)
  record.signal = null
  record.onAbort = null
}

/**
 * Move at most one chunk per active stream per tick. Called by `flushHttp` and
 * `flushServers` after the response batch is submitted, so a chunk pulled on
 * tick N is written on tick N+1 (or as soon as the socket has credit).
 */
export function flushStreams(server, kind) {
  if (streams.size === 0) return
  const now = Date.now()
  for (const record of [...streams.values()]) {
    if (record.server !== server || record.kind !== kind) continue
    const credit = coreBridge().op(opFor(record, 'credit'), record.server, record.id)
    if (credit === 0xffffffff) {
      cancelStream(record)
      continue
    }
    if (credit > 0) record.blockedSince = null
    else {
      record.blockedSince ??= now
      if (now - record.blockedSince >= STREAM_STALL_MS) {
        cancelStream(record)
        continue
      }
    }
    if (record.pending) {
      if (credit > 0) writePending(record)
    } else if (record.done) {
      endStream(record)
    } else if (credit > 0) {
      startRead(record)
    }
  }
}


const writePending = (record) => {
  if (!record.pending) {
    if (record.done) endStream(record)
    return
  }
  const pending = record.pending
  const end = record.done && pending.length === 0
  const accepted = coreBridge().op(opFor(record, 'write'), record.server, record.id, pending, end)
  if (accepted < 0) return cancelStream(record)
  if (accepted > 0) record.pending = pending.subarray(accepted)
  if (record.pending.length > 0) return
  record.pending = null
  release(record)
  if (end) return closeStream(record)
  if (record.done) endStream(record)
}

const endStream = (record) => {
  if (record.closed) return
  const accepted = coreBridge().op(opFor(record, 'write'), record.server, record.id, EMPTY, true)
  if (accepted < 0) return cancelStream(record)
  closeStream(record)
}

const startRead = (record) => {
  if (record.reading || record.done || record.pending !== null || record.closed) return
  record.reading = true
  record.reader.read().then(onRead(record), onReadError(record))
}

const onRead = (record) => (result) => {
  record.reading = false
  if (result.done) {
    record.done = true
    return
  }
  record.pending = chunkBytes(result.value)
  record.raw = result.value
}

const onReadError = (record) => () => {
  record.reading = false
  cancelStream(record)
}

const release = (record) => {
  if (record.raw && typeof record.raw.release === 'function') record.raw.release()
  record.raw = null
}

const cancelStream = (record) => {
  if (record.closed) return
  record.closed = true
  streams.delete(record.id)
  detachAbort(record)
  record.reader.cancel().catch(noop)
  coreBridge().op(opFor(record, 'cancel'), record.server, record.id)
}

const closeStream = (record) => {
  if (record.closed) return
  record.closed = true
  streams.delete(record.id)
  detachAbort(record)
  release(record)
}

const streamBridgeError = () =>
  new Error('rt:net: streaming response bodies need the native bridge (run under jsrex)')

const EMPTY_BYTES = new Uint8Array(0)

export function bodyToBytes(body) {
  if (body == null) return null
  if (typeof body === 'string') return body.length === 0 ? EMPTY_BYTES : encodeUtf8(body)
  if (body instanceof Uint8Array) return body
  if (body instanceof ArrayBuffer) return new Uint8Array(body)
  if (typeof SharedArrayBuffer !== 'undefined' && body instanceof SharedArrayBuffer) {
    return new Uint8Array(body)
  }
  if (ArrayBuffer.isView(body)) return new Uint8Array(body.buffer, body.byteOffset, body.byteLength)
  throw unsupportedBody(body)
}

const unsupportedBody = (body) => {
  const name = body?.constructor?.name ?? typeof body
  const hint = BODY_HINTS[name] ?? 'pass a string, Uint8Array, ArrayBuffer, or ArrayBufferView'
  return new TypeError(`rt:net: unsupported body type ${name}; ${hint}`)
}

/** Is `body` a `ReadableStream` (a live response body)? */
export function isStreamBody(body) {
  return body != null && typeof body.getReader === 'function'
}

/**
 * A `ReadableStream` over a native body stream: each `pull` asks for one drain's
 * worth of chunks, so the consumer's demand drives the reads (backpressure). A
 * chunk is a zero-copy arena view (release it, or let GC) or copied bytes.
 */
export function streamBody(pull, cancel, streamId, onDone = noop) {
  const token = {}
  const record = { closed: false, pulling: false, pulledAt: Date.now(), release: null }
  const release = () => {
    if (record.closed) return
    record.closed = true
    responseBodies.delete(record)
    onDone()
    cancel(streamId).catch(noop)
  }
  const finish = () => {
    record.closed = true
    responseBodies.delete(record)
    streamReleases?.unregister(token)
  }
  record.release = release
  const stream = new globalThis.ReadableStream({
    async pull(controller) {
      record.pulling = true
      try {
        const reply = await pull(streamId)
        for (const chunk of reply.chunks) controller.enqueue(chunkToBytes(chunk))
        if (reply.done) {
          finish()
          controller.close()
          onDone()
        }
      } catch (error) {
        release()
        throw error
      } finally {
        record.pulling = false
        record.pulledAt = Date.now()
      }
    },
    cancel() {
      streamReleases?.unregister(token)
      release()
    },
  })
  streamReleases?.register(stream, release, token)
  responseBodies.add(record)
  return stream
}

/**
 * Cancel every response body that has sat with no pull for the stall limit. A
 * pull in flight is not stalled: it is waiting on the peer, not abandoned.
 */
export function flushResponseBodies(now = Date.now()) {
  for (const record of [...responseBodies]) {
    if (record.pulling) continue
    if (now - record.pulledAt >= STREAM_STALL_MS) record.release()
  }
}

/** Materialize one native chunk: a zero-copy arena view, or copied bytes. */
export function chunkToBytes(chunk) {
  const core = coreBridge()
  if (chunk.bodyRef && core && typeof core.view === 'function') return core.view(chunk.bodyRef, true)
  return chunk.body ?? new Uint8Array(0)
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

/** Consume a stream into one `Uint8Array`, releasing any arena views. */
export async function readAllBody(stream) {
  const reader = stream.getReader()
  const parts = []
  let total = 0
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    if (value == null) continue
    // A borrowed arena view must be copied before release; a chunk the bridge
    // already materialized is owned here and is kept as-is.
    const part = typeof value.release === 'function' ? new Uint8Array(value) : value
    if (typeof value.release === 'function') value.release()
    parts.push(part)
    total += part.length
  }
  if (parts.length === 1) return parts[0]
  const out = new Uint8Array(total)
  let off = 0
  for (const part of parts) {
    out.set(part, off)
    off += part.length
  }
  return out
}
