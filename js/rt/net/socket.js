// rt:net server WebSocket — the shared upgrade handshake and the server-side socket.
//
//   const ws = upgrade(request) // null when the request is not a WS upgrade
//   if (ws) {
//     echo(ws)
//     return ws.response
//   }
//
// The engine is transport-agnostic: a request carries its server entry, which
// knows its `ops` — the plaintext `op_net_ws_*` or the TLS `op_http_ws_*` — so the
// same `upgrade`/flush/deliver code serves both `serve()` and `serve({ tls })`.
// Inbound frames are a signal/promise surface exactly like the client
// (`js/rt/net/websocket.js`): await `ws.recv()`, read the `message` signal, or
// `for await (const frame of ws.frames())`. Sending is `ws.send(...)`. No
// `onmessage`, no `EventEmitter` (contracts.md §3).

import { signal } from '../signals.js'
import { native } from './bridge.js'
import { Response } from './response.js'

const encoder = new TextEncoder()
const decoder = new TextDecoder()

const OPEN = 1
const CLOSING = 2
const CLOSED = 3

const CLOSE_NO_STATUS = 1005

const KINDS = ['text', 'binary', 'ping', 'pong', 'close']
const KIND_TEXT = 0
const KIND_BINARY = 1
const NO_CODE = 0xffffffff
const MAX_BATCH = 256

const the_error = (e) => e
const SENT = Promise.resolve({ ok: true })

const pendingFlush = new Set()
const deferredUpgrades = new Map()
let flushScheduled = false

/** Flush every socket that buffered output since the last tick. */
export const flushPending = () => {
  for (const socket of pendingFlush) socket._flushOut()
}

/** Flush once the current microtask batch is done, so a send produced by a
 * handler that does not immediately await again still leaves this tick. */
const flushSoon = () => {
  if (flushScheduled) return
  flushScheduled = true
  queueMicrotask(() => {
    flushScheduled = false
    if (pendingFlush.size > 0) flushPending()
  })
}

const sendBatch = (socket) => {
  try {
    return native(socket._ops.send, socket.serverId, socket.connId, socket._blob)
  } catch (error) {
    return error
  }
}

const toBytes = async (data) => {
  if (typeof data === 'string') return encoder.encode(data)
  if (typeof Blob !== 'undefined' && data instanceof Blob) return new Uint8Array(await data.arrayBuffer())
  if (data instanceof ArrayBuffer) return new Uint8Array(data)
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  return data
}

/** Bytes without a promise; `null` means the value needs an async read (Blob). */
const toBytesNow = (data) => {
  if (typeof data === 'string') return encoder.encode(data)
  if (data instanceof ArrayBuffer) return new Uint8Array(data)
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  return null
}

const hasToken = (value, token) => value.split(',').some((part) => part.trim().toLowerCase() === token)

const isUpgrade = (req) => {
  const headers = req?.headers
  if (!headers) return false
  return (
    (headers.get('upgrade') ?? '').toLowerCase() === 'websocket' &&
    hasToken(headers.get('connection') ?? '', 'upgrade') &&
    headers.get('sec-websocket-version') === '13' &&
    (headers.get('sec-websocket-key') ?? '').length > 0
  )
}

/** The `op_*_ws_*` name set a server entry carries, from a transport's bridge. */
export const wsOps = (ops) => ({
  upgrade: ops.wsUpgrade,
  events: ops.wsEvents,
  send: ops.wsServerSend,
  ping: ops.wsServerPing,
  close: ops.wsServerClose,
})

/** Accept a WebSocket upgrade request, or return null for an ordinary request. */
export function upgrade(req) {
  const entry = req._server()
  if (!entry || !isUpgrade(req)) return null
  const socket = new ServerWebSocket(req, entry)
  entry.wsEver = true
  entry.sockets.set(socket.connId, socket)
  return socket
}

/** Submit every upgrade begun this tick and open its socket. An upgrade that
 * hits transmit-pool pressure stays queued and retries next tick. */
export function flushUpgrades(core, serverId, upgrades, ops) {
  const queued = (deferredUpgrades.get(serverId) ?? []).concat(upgrades)
  const retry = []
  for (const item of queued) {
    if (!attemptUpgrade(core, serverId, item, ops)) retry.push(item)
  }
  if (retry.length > 0) deferredUpgrades.set(serverId, retry)
  else deferredUpgrades.delete(serverId)
}

const attemptUpgrade = (core, serverId, item, ops) => {
  try {
    core.op(ops.upgrade, {
      server: serverId,
      conn: item.conn,
      key: item.socket.key,
    })
  } catch (error) {
    return false
  }
  item.socket._accept()
  return true
}

/** Route this tick's decoded frames to their server sockets. `combined` is the
 * tick's drain reply when the caller already fetched it in one native call. */
export function deliverFrames(core, serverId, entry, ops, combined) {
  flushPending()
  // A server that never upgraded a connection has no WS events to collect.
  if (!combined && entry.sockets.size === 0 && entry.wsEver !== true) return
  const blob = combined ? combined.events : core.op(ops.events, serverId)?.events
  if (!blob || blob.byteLength < 4) return
  const view = new DataView(blob.buffer, blob.byteOffset, blob.byteLength)
  const count = view.getUint32(0, true)
  let off = 4
  for (let i = 0; i < count; i++) {
    const conn = view.getUint32(off, true)
    const kindCode = view.getUint32(off + 4, true)
    const len = view.getUint32(off + 8, true)
    const code = view.getUint32(off + 12, true)
    const reasonLen = view.getUint32(off + 16, true)
    const start = off + 20
    const kind = KINDS[kindCode] ?? 'binary'
    const data = blob.subarray(start, start + len)
    const reason = reasonLen > 0 ? decoder.decode(blob.subarray(start + len, start + len + reasonLen)) : ''
    off = start + len + reasonLen
    const socket = entry.sockets.get(conn)
    if (!socket) continue
    socket._deliver(kind, data, code === NO_CODE ? undefined : code, reason)
    if (kind === 'close') entry.sockets.delete(conn)
  }
  if (count > 0) flushSoon()
}

/**
 * The server end of an accepted WebSocket. Its inbound frames are observed by
 * awaiting `recv()` or reading the `message` signal — never a callback.
 */
export class ServerWebSocket extends EventTarget {
  constructor(req, entry, connId = 0) {
    super()
    this.url = req ? req.url : ''
    this.serverId = req ? req.serverId : entry.id
    this.connId = req ? req.connId : connId
    this.key = req ? req.headers.get('sec-websocket-key') : null
    this.extensions = req ? req.headers.get('sec-websocket-extensions') : null
    this.message = signal(null)
    this.readyState = OPEN
    this.closed = false
    this.code = undefined
    this.reason = ''
    this._queue = []
    this._pending = null
    this._blob = null
    this._blobView = null
    this._count = 0
    this._used = 4
    this._lastText = null
    this._lastBytes = null
    this._messageListeners = 0
    this._open = false
    this._entry = entry
    this._ops = entry.ops
    const accepted = Promise.withResolvers()
    this.ready = accepted.promise
    this._accepted = accepted
    this.response = websocketResponse(this)
  }

  addEventListener(type, listener, options) {
    if (type === 'message') this._messageListeners += 1
    super.addEventListener(type, listener, options)
  }

  removeEventListener(type, listener, options) {
    if (type === 'message' && this._messageListeners > 0) this._messageListeners -= 1
    super.removeEventListener(type, listener, options)
  }

  _accept() {
    this._open = true
    this._accepted.resolve(this)
    this.dispatchEvent(new Event('open'))
  }

  _deliver(kind, data, code, reason) {
    const frame = kind === 'close' ? this._finish(code, reason) : this._message(kind, data)
    this._resume(frame)
  }

  _message(kind, data) {
    const text = kind === 'text' ? decoder.decode(data) : data
    this._lastText = kind === 'text' ? text : null
    this._lastBytes = kind === 'text' ? data : null
    const frame = { type: kind, data: text }
    this.message.value = frame
    if (this._messageListeners > 0) this.dispatchEvent(new CustomEvent('message', { detail: frame }))
    return frame
  }

  _finish(code, reason) {
    this.closed = true
    this.readyState = CLOSED
    this.code = code ?? CLOSE_NO_STATUS
    this.reason = reason ?? ''
    this.dispatchEvent(new Event('close'))
    return { type: 'close', code: this.code, reason: this.reason }
  }

  _resume(frame) {
    if (this._pending) {
      const pending = this._pending
      this._pending = null
      pending.resolve(frame)
    } else {
      this._queue.push(frame)
    }
  }

  /** Await the next inbound frame; a `close` frame ends the stream. */
  recv() {
    if (this._queue.length > 0) return Promise.resolve(this._queue.shift())
    if (this.closed) return Promise.resolve({ type: 'close', code: this.code, reason: this.reason })
    this._flushOut()
    const pending = Promise.withResolvers()
    this._pending = pending
    return pending.promise
  }

  /** Iterate inbound frames until the connection closes. */
  async *frames() {
    for (;;) {
      const frame = await this.recv()
      if (frame.type === 'close') return
      yield frame
    }
  }

  /** Send a text (string) or binary (`Uint8Array`/`ArrayBuffer`) message. */
  send(data) {
    const kind = typeof data === 'string' ? KIND_TEXT : KIND_BINARY
    if (!this._open) return this.ready.then(() => this.send(data))
    if (data === this._lastText && this._lastText !== null) {
      this._enqueue(KIND_TEXT, this._lastBytes)
      return SENT
    }
    const bytes = toBytesNow(data)
    if (bytes !== null) {
      this._enqueue(kind, bytes)
      return SENT
    }
    if (typeof Blob !== 'undefined' && data instanceof Blob) {
      return data.arrayBuffer().then((buffer) => this._enqueue(kind, new Uint8Array(buffer)))
    }
    return this.ready.then(() => this._enqueue(kind, data))
  }

  _enqueue(kind, bytes) {
    const need = this._used + 8 + bytes.length
    this._reserve(need)
    this._blobView.setUint32(this._used, kind, true)
    this._blobView.setUint32(this._used + 4, bytes.length, true)
    this._blob.set(bytes, this._used + 8)
    this._used = need
    this._count += 1
    if (this._count >= MAX_BATCH) this._flushOut()
    else {
      pendingFlush.add(this)
      flushSoon()
    }
    return { ok: true }
  }

  _reserve(need) {
    if (this._blob && this._blob.length >= need) return
    const grown = new Uint8Array(Math.max(need, 512))
    if (this._used > 4) grown.set(this._blob.subarray(0, this._used))
    this._blob = grown
    this._blobView = new DataView(grown.buffer)
  }

  /** Submit everything buffered for this socket, or keep it queued for the
   * next tick when the native transmit pool is momentarily full. */
  _flushOut() {
    if (this._count === 0) {
      pendingFlush.delete(this)
      return
    }
    this._blobView.setUint32(0, this._count, true)
    const result = sendBatch(this)
    if (result instanceof Error || result === false) {
      pendingFlush.add(this)
      return
    }
    this._count = 0
    this._used = 4
    pendingFlush.delete(this)
  }

  /** Send a ping control frame. */
  async ping(data = '') {
    await this.ready
    this._flushOut()
    const bytes = await toBytes(data)
    return native(this._ops.ping, { server: this.serverId, conn: this.connId, data: bytes })
  }

  /** Send a close frame; the connection closes once its output drains. */
  async close(code = 1000, reason = '') {
    if (this.closed) return
    this._flushOut()
    this.closed = true
    this.readyState = CLOSING
    this._entry?.sockets.delete(this.connId)
    try {
      return await native(this._ops.close, {
        server: this.serverId,
        conn: this.connId,
        code,
        reason: String(reason),
      })
    } catch (error) {
      return the_error(error)
    }
  }
}

/** Wrap a connection that arrived already upgraded (no handshake to run). */
export function adoptServerSocket(entry, connId) {
  const socket = new ServerWebSocket(null, entry, connId)
  entry.wsEver = true
  entry.sockets.set(connId, socket)
  socket._accept()
  return socket
}

const websocketResponse = (socket) => {
  const response = new Response(null, { status: 101 })
  response.websocketSocket = socket
  return response
}
