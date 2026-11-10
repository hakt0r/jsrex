// rt:net WebSocket — a client socket whose inbound flow is a signal/promise.
//
//   const ws = new WebSocket('ws://host/path')
//   await ws.ready            // handshake done (promise); ws.opened is a signal
//   await ws.send('hi')       // string -> text, Uint8Array -> binary
//   const frame = await ws.recv()   // { type, data }; ws.message is a signal
//   for await (const f of ws.frames()) { ... }
//   await ws.close(1000, 'bye')
//
// No `onmessage`, no `EventEmitter` (contracts.md §3): a message is observed by
// awaiting `recv()` (a promise) or reading the `message` signal it updates.

import { signal } from '../signals.js'
import { OPS, native } from './bridge.js'

const encoder = new TextEncoder()
const decoder = new TextDecoder()

const CONNECTING = 0
const OPEN = 1
const CLOSING = 2
const CLOSED = 3

const CLOSE_ABNORMAL = 1006
const CLOSE_NO_STATUS = 1005

const the_error = (e) => e
const noop = () => {}

const toBytes = async (data) => {
  if (typeof data === 'string') return encoder.encode(data)
  if (typeof Blob !== 'undefined' && data instanceof Blob) return new Uint8Array(await data.arrayBuffer())
  if (data instanceof ArrayBuffer) return new Uint8Array(data)
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  return data
}

const decode = (event) => (event.kind === 'text' ? decoder.decode(event.data) : event.data)

const isSecure = (url) => /^wss:/i.test(url)

const PLAINTEXT_OPS = {
  connect: OPS.wsConnect,
  recv: OPS.wsRecv,
  send: OPS.wsSend,
  ping: OPS.wsPing,
  close: OPS.wsClose,
}

const SECURE_OPS = {
  connect: 'op_http_ws_connect',
  recv: 'op_http_ws_recv',
  send: 'op_http_ws_send',
  ping: 'op_http_ws_ping',
  close: 'op_http_ws_close',
}

/** A client WebSocket. */
export class WebSocket extends EventTarget {
  constructor(url, options = {}) {
    super()
    this.url = String(url)
    this.options = options
    this.ops = isSecure(this.url) ? SECURE_OPS : PLAINTEXT_OPS
    this.readyState = CONNECTING
    this.message = signal(null)
    this.opened = signal(false)
    this.closed = false
    this.id = 0
    this.code = undefined
    this.reason = ''
    this.ready = this._connect()
  }

  async _connect() {
    const reply = await native(this.ops.connect, { url: this.url, ...this.options }).catch(the_error)
    if (reply instanceof Error) {
      this.readyState = CLOSED
      this.closed = true
      this.dispatchEvent(new Event('error'))
      throw reply
    }
    this.id = reply.id
    this.readyState = OPEN
    this.opened.value = true
    this.dispatchEvent(new Event('open'))
    return this.id
  }

  _finish(event) {
    this.closed = true
    this.readyState = CLOSED
    this.opened.value = false
    this.code = event instanceof Error ? CLOSE_ABNORMAL : event.code ?? CLOSE_NO_STATUS
    this.reason = event instanceof Error ? '' : event.reason ?? ''
    this.dispatchEvent(new Event('close'))
    return { type: 'close', code: this.code, reason: this.reason }
  }

  /** Await the next inbound frame; a `close` frame ends the stream. */
  async recv() {
    if (this.closed) return { type: 'close', code: this.code, reason: this.reason }
    const id = await this.ready
    const event = await native(this.ops.recv, { id }).catch(the_error)
    if (event instanceof Error || event.kind === 'close') {
      if (event instanceof Error) {
        console.error('ws-client-error:', event.message)
        this.dispatchEvent(new Event('error'))
      }
      return this._finish(event)
    }
    const frame = { type: event.kind, data: decode(event) }
    this.message.value = frame
    this.dispatchEvent(new CustomEvent('message', { detail: frame }))
    return frame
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
  async send(data) {
    const id = await this.ready
    const kind = typeof data === 'string' ? 'text' : 'binary'
    const bytes = await toBytes(data)
    return native(this.ops.send, { id, kind, data: bytes })
  }

  /** Send a ping control frame. */
  async ping(data = '') {
    const id = await this.ready
    const bytes = await toBytes(data)
    return native(this.ops.ping, { id, data: bytes })
  }

  /** Send a close frame. */
  async close(code = 1000, reason = '') {
    if (this.closed) return
    await this.ready.catch(noop)
    this.readyState = CLOSING
    this.closed = true
    return native(this.ops.close, { id: this.id, code, reason: String(reason) })
  }
}

WebSocket.CONNECTING = CONNECTING
WebSocket.OPEN = OPEN
WebSocket.CLOSING = CLOSING
WebSocket.CLOSED = CLOSED
