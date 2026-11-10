// rt:net flush — the per-tick compact server seam (one drain, one submit).

import { coreBridge, OPS } from './bridge.js'
import { Request } from './request.js'
import { Response } from './response.js'
import { servers } from './servers.js'
import { ensureRespBuf, writeHeadersInto } from './compact.js'
import { cancelRequestBodyStream, flushRequestStreams, flushResponseBodies, flushStreams, releaseRequestBodyStream } from './body.js'
import { deliverFrames, flushUpgrades, wsOps } from './socket.js'

const pathEnc = new globalThis.TextEncoder()

const WS = wsOps(OPS)

const isThenable = (value) => value != null && typeof value.then === 'function'

const ensureResponse = (response) =>
  response instanceof Response
    ? response
    : new Response('rt:net: a handler must return a Response', { status: 500 })

const serverError = (error) =>
  new Response(`rt:net: handler failed: ${error?.message ?? error}`, { status: 500 })

const takePending = (entry) => (entry.pendingResponses?.length > 0 ? entry.pendingResponses.splice(0) : null)

/** Wake the tick loop: a settled handler's response is only flushed by a tick. */
const wake = (core) => {
  if (core && typeof core.op === 'function') core.op('op_core_wake')
}

const deferResponse = (entry, conn, keep, outcome, stream, core) => {
  const ready = (entry.pendingResponses ??= [])
  Promise.resolve(outcome).then(
    (response) => {
      ready.push({ conn, keep, stream, response: ensureResponse(response) })
      wake(core)
    },
    (error) => {
      ready.push({ conn, keep, stream, response: serverError(error) })
      wake(core)
    },
  )
}

const reapBodies = (id, responses) => {
  for (const { stream } of responses) if (stream) releaseRequestBodyStream('net', id, stream)
}

/** Streams only exist after a server has produced one; until then the tick can
 * skip both body sweeps (each allocates an iterator array). */
const flushTrackStreams = (id, entry) => {
  if (entry.hasStreams) flushStreams(id, 'net')
  if (entry.hasRequestStreams) flushRequestStreams(id, 'net')
}

/** A per-tick `Uint8Array` view over an arena (the recv arena holds raw heads). */
const arenaBytes = (core, cache, id) => {
  if (id !== cache.id) {
    cache.id = id
    cache.view = new Uint8Array(core.arena(id))
  }
  return cache.view
}

/**
 * rt-core integration seam: run one tick for every live server.
 *
 * One `op_net_drain` hands JS a single packed blob of every ready request; JS
 * runs the handler for each and writes every response into one packed blob,
 * submitted by a single `op_net_submit`. No per-request op call, no per-request
 * serde object graph (CONTRACTS §4 still holds: one drain ⇒ one `batch()`).
 */
export function flushServers() {
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') return
  flushResponseBodies()
  const arenas = { id: -1, view: null }
  for (const [id, entry] of servers) {
    // A server that has upgraded a connection gets its drained requests and
    // this tick's frames from one native call; otherwise use the plain drain.
    const combined = entry.wsEver ? core.op(WS.events, id) : null
    const drained = combined ?? core.op(OPS.drain, id)
    const blob = combined ? combined.requests : drained.blob
    const pending = takePending(entry)
    let responses = pending
    let upgrades = null
    // Reassign only on a real move: the signal setter is a no-op for the same
    // value, but the per-tick call is not free.
    if (typeof drained.connections === 'number' && drained.connections !== entry.lastConnections) {
      entry.lastConnections = drained.connections
      entry.connectionCount.value = drained.connections
    }
    // Frames are delivered before request handlers so a handler throw cannot
    // strand a tick's already-fetched frames.
    deliverFrames(core, id, entry, WS, combined)
    if (blob && blob.byteLength >= 8) {
      const u32 = new Uint32Array(blob.buffer, blob.byteOffset, blob.byteLength >> 2)
      const count = u32[0]
      responses ??= []
      for (let i = 0; i < count; i++) {
        const b = 2 + i * 12
        const conn = u32[b]
        const flags = u32[b + 1]
        const metaArena = u32[b + 2]
        const metaOff = u32[b + 3]
        const metaLen = u32[b + 4]
        const bodyArena = u32[b + 5]
        const bodyOff = u32[b + 6]
        const bodyLen = u32[b + 7]
        const hasArena = u32[b + 8]
        const poolBodyOff = u32[b + 9]
        const poolBodyLen = u32[b + 10]
        const bodyStream = u32[b + 11] || null
        if (bodyStream !== null) entry.hasRequestStreams = true
        const keep = (flags & 1) !== 0
        // The head usually lives in the receive arena, referenced in place.
        const metaView = metaArena === 0xffffffff ? blob : arenaBytes(core, arenas, metaArena)
        let body = null
        if (hasArena) {
          body = core.view({ arena: bodyArena, offset: bodyOff, len: bodyLen }, false)
        } else if (poolBodyLen) {
          body = new Uint8Array(blob.buffer, blob.byteOffset + poolBodyOff, poolBodyLen)
        }
        const request = Request.fromRawHead(conn, keep, metaView, metaOff, metaLen, body, id, entry, bodyStream)
        const outcome = entry.handler(request)
        if (isThenable(outcome)) {
          deferResponse(entry, conn, keep, outcome, bodyStream, core)
          continue
        }
        // `null`/`undefined` means the handler took ownership of the request
        // (e.g. it handed the connection to a worker via `passConnection`): no
        // response is written for it.
        if (outcome == null) {
          cancelRequestBodyStream('net', id, bodyStream)
          continue
        }
        if (!(outcome instanceof Response)) {
          throw new TypeError('rt:net: a handler must return a Response')
        }
        // An upgrade answers 101 itself (native validates the key and switches
        // the connection to frame mode); it is not part of the response batch.
        if (outcome.websocketSocket) {
          cancelRequestBodyStream('net', id, bodyStream)
          ;(upgrades ??= []).push({ conn, socket: outcome.websocketSocket })
          continue
        }
        responses.push({ conn, keep, stream: bodyStream, response: outcome })
      }
    }
    // A handler that answered asynchronously settles here, not in the request
    // loop above; an upgrade it returned must still reach `flushUpgrades`.
    if (responses !== null && responses.some((item) => item.response.websocketSocket)) {
      const ready = []
      for (const item of responses) {
        if (item.response.websocketSocket) {
          ;(upgrades ??= []).push({ conn: item.conn, socket: item.response.websocketSocket })
          if (item.stream) cancelRequestBodyStream('net', id, item.stream)
        } else {
          ready.push(item)
        }
      }
      responses = ready.length > 0 ? ready : null
    }
    if (upgrades !== null) flushUpgrades(core, id, upgrades, WS)
    flushTrackStreams(id, entry)
    if (responses === null) {
      continue
    }
    if (responses.length === 0) {
      continue
    }

    // `sse(...)` responses stream; so do `ReadableStream` bodies. Both use the
    // descriptor fallback and are pulled once per tick.
    let anySse = drained.sse === true
    for (const { response } of responses) {
      if (response.sseSource != null || response.isStream) anySse = true
    }
    if (anySse) entry.hasStreams = true
    if (anySse) {
      core.op(OPS.respond, id, responses.map((x) => ({
        ...x.response.toDescriptor(id, 'net', x.conn),
        requestStream: x.stream ?? null,
        conn: x.conn,
        keep: x.keep,
      })))
      reapBodies(id, responses)
      if (entry.hasStreams) flushStreams(id, 'net')
      continue
    }

    const count = responses.length
    const REC = 48
    let need = 4 + count * REC + 64
    for (const { response } of responses) {
      for (const [name, value] of response.headers) {
        need += (name.length + value.length) * 4 + 8
      }
      if (response.file) need += response.file.path.length + 8
      else {
        const b = response.bodyBytes
        if (b && !response.isZeroCopy) need += b.length
      }
    }
    const buf = ensureRespBuf(need)

    let poolOff = 4 + count * REC
    const wu = new Uint32Array(buf.buffer, 0, buf.length >> 2)
    wu[0] = count
    let i = 0
    for (const { conn, keep, stream, response } of responses) {
      const b = 1 + i++ * (REC >> 2)
      wu[b] = conn
      wu[b + 1] = response.status
      wu[b + 2] = (keep ? 1 : 0) | ((stream ?? 0) << 1)
      wu[b + 3] = 0
      const headStart = poolOff
      poolOff = writeHeadersInto(buf, poolOff, response.headers)
      wu[b + 4] = headStart
      wu[b + 5] = poolOff - headStart

      // Body: kind 0 inline (copied), 1 external arena (in place), 2 file.
      let bodyOff = 0
      let bodyLen = 0
      let kind = 0
      let arena = 0
      let extOff = 0
      let extLen = 0
      if (response.file) {
        kind = 2
        bodyOff = poolOff
        poolOff += pathEnc.encodeInto(response.file.path, buf.subarray(poolOff)).written
        bodyLen = poolOff - bodyOff
      } else if (response.isZeroCopy && response.bodyBytes) {
        const ref = core.op('op_net_body_register', response.bodyBytes)
        kind = 1
        arena = ref.arena
        extOff = ref.offset
        extLen = ref.len
      } else {
        const body = response.bodyBytes
        bodyOff = poolOff
        if (body && body.length) {
          buf.set(body, poolOff)
          poolOff += body.length
        }
        bodyLen = body ? body.length : 0
      }
      wu[b + 6] = bodyOff
      wu[b + 7] = bodyLen
      wu[b + 8] = kind
      wu[b + 9] = arena
      wu[b + 10] = extOff
      wu[b + 11] = extLen
    }
    core.op(OPS.submit, id, buf.subarray(0, poolOff))
    reapBodies(id, responses)
    if (entry.hasStreams) flushStreams(id, 'net')
  }
}
