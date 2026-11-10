// rt:http dispatch — the rt-core integration seam for one HTTPS server's batch.

import { batch } from '../signals.js'
import { Request, Response } from '../net.js'
import { releaseRequestBodyStream } from '../net/body.js'
import { coreBridge } from './bridge.js'
import { servers } from './servers.js'

const SLOT_DEADLINE = 30_000
const MAX_UNSETTLED_PER_CONN = 32

const isThenable = (value) => value != null && typeof value.then === 'function'

const ensureResponse = (response) =>
  response instanceof Response
    ? response
    : new Response('rt:http: a handler must return a Response', { status: 500 })

const serverError = (error) =>
  new Response(`rt:http: handler failed: ${error?.message ?? error}`, { status: 500 })

const gatewayTimeout = () => new Response('rt:http: handler timed out', { status: 504 })

const unavailable = () => new Response('rt:http: too many pending requests on this connection', { status: 503 })

// One shape for every slot, so the hot-loop property reads stay monomorphic.
const slotFor = (conn, h2, stream) => ({
  ready: false,
  abandoned: false,
  tracking: false,
  pending: null,
  descriptor: null,
  upgrade: null,
  tunnel: null,
  deadline: 0,
  conn,
  h2,
  stream,
})

const FLAG_KEEP = 1
const FLAG_H2 = 2
const FLAG_NATIVE = 4
const FLAG_BODY_REF = 8
const HEADER_WORDS = 2
const RECORD_WORDS = 12
const EMPTY_WORDS = new Uint32Array(0)
const decoder = new globalThis.TextDecoder()

// The dispatch buffer is one pooled allocation reused every tick, so its views
// are rebuilt only when the geometry changes; a steady-state tick allocates no
// typed array at all.
let viewBuffer = null
let viewOffset = 0
let viewBytes = -1
let words = EMPTY_WORDS
let data = null

const ensureViews = (blob) => {
  if (blob === null) {
    words = EMPTY_WORDS
    data = null
    viewBuffer = null
    return
  }
  if (viewBuffer === blob.buffer && viewOffset === blob.byteOffset && viewBytes === blob.byteLength) return
  viewBuffer = blob.buffer
  viewOffset = blob.byteOffset
  viewBytes = blob.byteLength
  words = new Uint32Array(blob.buffer, blob.byteOffset, blob.byteLength >> 2)
  data = new DataView(blob.buffer, blob.byteOffset, blob.byteLength)
}

const alignedBlob = (blob) => (blob !== null && (blob.byteOffset & 3) !== 0 ? new Uint8Array(blob) : blob)

const arenaBytes = (core, cache, id) => {
  if (id !== cache.id) {
    cache.id = id
    cache.view = new Uint8Array(core.arena(id))
  }
  return cache.view
}

/**
 * rt-core integration seam: apply one tick's drained batch for an HTTPS server.
 * Requests arrive as one packed blob (see `Server::dispatch_fast`), so no
 * per-request serde object graph crosses the bridge. Each handler call becomes
 * a slot, ready immediately or when its promise settles; the flush submits
 * ready slots in dispatch order, inside one `batch()` (CONTRACTS §4).
 */
export function __dispatch(serverId, blob = null) {
  const entry = servers.get(serverId)
  if (!entry) throw new Error(`rt:http: unknown server ${serverId}`)
  const core = coreBridge()
  const slots = []
  const outstanding = entry.outstanding
  const pressure = outstanding.length === 0 ? null : unsettledByConn(outstanding)
  blob = alignedBlob(blob)
  ensureViews(blob)
  const count = words.length === 0 ? 0 : words[0]
  const connections = words.length === 0 ? 0 : words[1]
  const arenas = { id: -1, view: null }
  let now = 0
  batch(() => {
    if (connections !== entry.lastConnections) {
      entry.lastConnections = connections
      entry.connectionCount.value = connections
    }
    for (let i = 0; i < count; i++) {
      const b = HEADER_WORDS + i * RECORD_WORDS
      const conn = words[b]
      const flags = words[b + 1]
      const h2 = (flags & FLAG_H2) !== 0
      const keep = (flags & FLAG_KEEP) !== 0
      const stream = words[b + 10] || null
      if (!h2 && pressure !== null && (pressure.get(conn) ?? 0) >= MAX_UNSETTLED_PER_CONN) {
        const slot = slotFor(conn, h2, stream)
        answer(serverId, slot, unavailable())
        slots.push(slot)
        continue
      }
      // A zero-copy body is a plaintext-arena ref, valid for this tick (§7); a
      // stitched body is a slice of the dispatch blob.
      let body = null
      if ((flags & FLAG_BODY_REF) !== 0) {
        body = core.view({ arena: words[b + 5], offset: words[b + 6], len: words[b + 7] }, false)
      } else if (words[b + 9] !== 0) {
        body = blob.subarray(words[b + 8], words[b + 8] + words[b + 9])
      }
      let request
      if ((flags & FLAG_NATIVE) !== 0) {
        let p = words[b + 11]
        const urlLen = data.getUint32(p, true)
        const methodLen = data.getUint32(p + 4, true)
        const headersLen = data.getUint32(p + 8, true)
        const trailersLen = data.getUint32(p + 12, true)
        p += 16
        const url = decoder.decode(blob.subarray(p, p + urlLen))
        p += urlLen
        const method = decoder.decode(blob.subarray(p, p + methodLen))
        p += methodLen
        const headers = decoder.decode(blob.subarray(p, p + headersLen))
        p += headersLen
        const trailers = decoder.decode(blob.subarray(p, p + trailersLen))
        request = Request.fromNative(url, method, headers, body, conn, serverId, entry, trailers, stream)
      } else {
        const headArena = words[b + 2]
        const headOff = words[b + 3]
        const headLen = words[b + 4]
        // Copy the head now. The arena slot behind it is recycled by the next
        // dispatch, while a handler may parse the head after an await.
        const head = arenaBytes(core, arenas, headArena).subarray(headOff, headOff + headLen)
        request = Request.fromRawHead(conn, keep, new Uint8Array(head), 0, headLen, body, serverId, entry, stream, 'http')
      }
      const slot = slotFor(conn, h2, stream)
      const response = entry.handler(request)
      if (isThenable(response)) {
        if (now === 0) now = Date.now()
        pressure?.set(conn, (pressure.get(conn) ?? 0) + 1)
        slot.pending = response
        slot.deadline = now + SLOT_DEADLINE
      } else {
        answer(serverId, slot, response)
      }
      slots.push(slot)
    }
  })
  return { slots }
}

const unsettledByConn = (outstanding) => {
  const counts = new Map()
  for (const slot of outstanding) {
    if (slot.ready || slot.abandoned) continue
    counts.set(slot.conn, (counts.get(slot.conn) ?? 0) + 1)
  }
  return counts
}

/** Fill `slot` with the handler's answer, in place. */
const answer = (serverId, slot, response) => {
  slot.ready = true
  slot.pending = null
  slot.deadline = 0
  // `null` means the handler took ownership of the request (e.g. it handed the
  // connection to another runtime); consume the slot without answering.
  if (response == null) {
    release(serverId, slot, null, null)
    return
  }
  if (!(response instanceof Response)) {
    throw new TypeError('rt:http: a handler must return a Response')
  }
  // An upgrade answers 101 itself (native validates the key and switches the
  // connection to frame mode); it is not part of the response batch.
  if (response.websocketSocket) {
    release(serverId, slot, 'upgrade', { conn: slot.conn, socket: response.websocketSocket })
    return
  }
  // A raw upgrade answers 101 and splices the connection to an upstream; it is
  // likewise submitted outside the positional response batch.
  if (response.tunnelSocket) {
    release(serverId, slot, 'tunnel', { conn: slot.conn, ...response.tunnelSocket })
    return
  }
  slot.descriptor = response.toDescriptor(serverId, 'http', slot.conn)
}

// The answer frees the body natively; `op_http_request_cancel` would close an
// HTTP/1.1 connection whose body is already complete.
const release = (serverId, slot, kind, payload) => {
  releaseRequestBodyStream('http', serverId, slot.stream)
  slot.stream = null
  if (kind === 'upgrade') slot.upgrade = payload
  else if (kind === 'tunnel') slot.tunnel = payload
}

/** Answer every unsettled slot past its deadline with 504, unblocking the conn. */
export const expireSlots = (entry, serverId) => {
  if (entry.outstanding.length === 0) return
  const now = Date.now()
  for (const slot of entry.outstanding) if (overdue(slot, now)) expire(slot, serverId)
}

const overdue = (slot, now) => !slot.ready && !slot.abandoned && slot.deadline <= now

const expire = (slot, serverId) => {
  slot.abandoned = true
  answer(serverId, slot, gatewayTimeout())
}

// The settled response is only flushed by a tick; wake a parked loop. A handler
// that settles inside the tick's own microtask turn (the common case) is
// flushed by `flushHttpRespond` before the loop can park, so it needs no wake.
const wake = () => {
  if (globalThis.__jsrexTicking === true) return
  const core = coreBridge()
  if (core && typeof core.op === 'function') core.op('op_core_wake')
}

/** Attach the settle handler to a pending slot so it becomes ready in place. */
export const trackSlot = (slot, serverId) => {
  if (!slot.pending || slot.tracking) return
  slot.tracking = true
  const done = (response) => {
    if (slot.abandoned) return
    answer(serverId, slot, response)
    wake()
  }
  slot.pending.then(
    (value) => done(ensureResponse(value)),
    (error) => done(serverError(error)),
  )
}
