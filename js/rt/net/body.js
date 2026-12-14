// rt:net body helpers — normalize and classify response/request bodies, and
// adapt a native body stream into a `ReadableStream`.

import { coreBridge } from './bridge.js'
import { encodeUtf8 } from './utf8.js'

export {
  cancelRequestBodyStream,
  flushRequestStreams,
  ownRequestBodyBytes,
  releaseRequestBodyStream,
  requestAllBytes,
  requestBodyStream,
  withAsyncIterator,
} from './body_request.js'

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



/**
 * How long a response body may sit with no downstream credit before it is
 * cancelled. A peer that keeps the connection open but never reads would
 * otherwise pin the upstream body (and its watched receive op) forever.
 */
const STREAM_STALL_MS = 60_000

const requestStreams = new Map()
// Native response bodies handed to JS but not yet fully read. A body nobody
// pulls (a proxied HEAD/204/304, a Response dropped before its body is read)
// must be cancelled, not left to the GC: its watched receive op keeps parking
// payload in the provided-buffer ring until recv reports `-ENOBUFS`.
const streams = new Map()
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
