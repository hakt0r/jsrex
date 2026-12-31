// Shared connected-stream and listener plumbing for `rt:net` Unix/TCP sockets.
//
// A connected stream supports sendmsg/recvmsg with `SCM_RIGHTS` descriptors,
// peer credentials, `TCP_NODELAY`, and close/cancel. A listener accepts one
// connection through the reactor's `Op::Accept`; its fd is exposed for
// `rt:os.waitAny`.

import { coreBridge, OPS, native } from './bridge.js'
import { reasonError } from '../async/abort.js'

const encoder = new TextEncoder()

const noop = () => {}
const the_error = (e) => e

const toBytes = (data) => {
  if (typeof data === 'string') return encoder.encode(data)
  if (data instanceof ArrayBuffer) return new Uint8Array(data)
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  return data
}

export const timeout_ms = (options) => {
  const value = options?.timeout
  if (value === undefined || value === null) return undefined
  return Math.max(0, Math.ceil(Number(value) || 0))
}

const timeout_error = (ms) =>
  Object.assign(new Error(`rt:net stream: operation timed out after ${ms} ms`), {
    name: 'TimeoutError',
    code: 'ETIMEDOUT',
  })

export const map_error = (error, ms) => {
  if (ms !== undefined && error?.name === 'TimedOut') return timeout_error(ms)
  return error
}

const close_fd_safe = (fd) => {
  try {
    native(OPS.unixCloseFd, Number(fd))
  } catch (error) {
    noop()
  }
}

const cancel_receive = (id) => {
  try {
    native(OPS.unixCancel, id)
  } catch (error) {
    noop()
  }
}

const cancel_accept = (id) => {
  try {
    native(OPS.streamCancel, id)
  } catch (error) {
    noop()
  }
}

const discard = (reply) => {
  if (!reply) return
  for (const fd of reply.fds ?? []) close_fd_safe(fd)
  const core = coreBridge()
  if (reply.data && typeof core?.release === 'function') core.release(reply.data)
}

const recv_args = (id, ms) => (ms === undefined ? { id } : { id, timeoutMs: ms })

const send_args = (id, bytes, fds, ms) =>
  ms === undefined ? { id, data: bytes, fds } : { id, data: bytes, fds, timeoutMs: ms }

const accept_args = (id, ms) => (ms === undefined ? { id } : { id, timeoutMs: ms })

/** A connected stream socket (Unix or TCP). */
export class StreamSocket {
  constructor() {
    this.id = 0
    this.fd = -1
    this.closed = true
  }

  _attach(reply) {
    this.id = reply.id
    this.fd = typeof reply.fd === 'number' ? reply.fd : -1
    this.closed = false
    return this
  }

  /**
   * Send `data`, attaching `fds` with SCM_RIGHTS on the first write. Resolves
   * to the number of bytes written. `options`: `{ timeout, signal }`.
   */
  async sendmsg(data, fds = [], options = {}) {
    if (this.closed) throw new Error('rt:net stream: socket is closed')
    const signal = options?.signal ?? null
    if (signal?.aborted) throw reasonError(signal)
    const bytes = toBytes(data)
    const ms = timeout_ms(options)
    let aborted = false
    const on_abort = () => { aborted = true }
    signal?.addEventListener('abort', on_abort, { once: true })
    const reply = await native(
      OPS.unixSend,
      send_args(this.id, bytes, Array.isArray(fds) ? fds.map(Number) : [], ms),
    ).catch(the_error)
    signal?.removeEventListener('abort', on_abort)
    if (aborted) throw reasonError(signal)
    if (reply instanceof Error) throw map_error(reply, ms)
    return reply.n
  }

  /**
   * Await one recvmsg as `{ data, fds }`, or `null` at EOF. `options`:
   * `{ timeout, signal }`. `timeout: 0` returns `null` immediately when no
   * message is ready, without blocking. A timeout leaves the socket usable.
   */
  async recvmsg(options = {}) {
    if (this.closed) return null
    const signal = options?.signal ?? null
    if (signal?.aborted) throw reasonError(signal)
    const ms = timeout_ms(options)
    let aborted = false
    const on_abort = () => {
      aborted = true
      cancel_receive(this.id)
    }
    signal?.addEventListener('abort', on_abort, { once: true })
    const reply = await native(OPS.unixRecv, recv_args(this.id, ms)).catch(the_error)
    signal?.removeEventListener('abort', on_abort)
    if (aborted) {
      if (!(reply instanceof Error)) discard(reply)
      throw reasonError(signal)
    }
    if (reply instanceof Error) throw map_error(reply, ms)
    if (reply === null || reply === undefined) return null
    const core = coreBridge()
    const data =
      reply.data && typeof core?.view === 'function'
        ? core.view(reply.data, true)
        : new Uint8Array(0)
    return { data, fds: Array.isArray(reply.fds) ? reply.fds : [] }
  }

  /** The connected peer's credentials (`{ pid, uid, gid }`). */
  async peerCred() {
    return native(OPS.streamPeerCred, { id: this.id })
  }

  /** The connected peer's IP address as `{ host, port }`, or `null` for Unix. */
  async peerAddress() {
    return native(OPS.streamPeerAddr, { id: this.id })
  }

  /** Set or clear `TCP_NODELAY`. */
  setNoDelay(enable = true) {
    native(OPS.streamSetNodelay, this.id, Boolean(enable))
    return this
  }

  /** Close a descriptor received from `recvmsg`. */
  closeFd(fd) {
    return native(OPS.unixCloseFd, Number(fd))
  }

  /** Close the socket and cancel any pending receive. */
  async close() {
    if (this.closed) return
    this.closed = true
    const reply = await native(OPS.unixClose, { id: this.id }).catch(the_error)
    if (reply instanceof Error) throw reply
  }
}

/** A listening stream socket (Unix or TCP). */
export class StreamListener {
  constructor() {
    this.id = 0
    this.fd = -1
    this.closed = true
    this.path = null
    this.abstract = null
    this.host = null
    this.port = 0
  }

  _attach(reply) {
    this.id = reply.id
    this.fd = typeof reply.fd === 'number' ? reply.fd : -1
    this.path = reply.path ?? null
    this.abstract = reply.abstract ?? null
    this.host = reply.host ?? null
    this.port = reply.port ?? 0
    this.closed = false
    return this
  }

  async _listen(args) {
    const reply = await Promise.resolve()
      .then(() => native(OPS.streamListen, args))
      .catch(the_error)
    if (reply instanceof Error) throw reply
    return this._attach(reply)
  }

  /** Accept one connection, or `null` when `timeout: 0` has none pending. */
  async accept(options = {}) {
    if (this.closed) return null
    const signal = options?.signal ?? null
    if (signal?.aborted) throw reasonError(signal)
    const ms = timeout_ms(options)
    let aborted = false
    const on_abort = () => {
      aborted = true
      cancel_accept(this.id)
    }
    signal?.addEventListener('abort', on_abort, { once: true })
    const reply = await native(OPS.streamAccept, accept_args(this.id, ms)).catch(the_error)
    signal?.removeEventListener('abort', on_abort)
    if (aborted) {
      if (!(reply instanceof Error) && reply) {
        native(OPS.unixClose, { id: reply.id }).catch(noop)
      }
      throw reasonError(signal)
    }
    if (reply instanceof Error) throw map_error(reply, ms)
    if (reply === null || reply === undefined) return null
    return new this._socket_class()._attach(reply)
  }

  /** Close the listener and cancel any pending accept. */
  async close() {
    if (this.closed) return
    this.closed = true
    const reply = await native(OPS.streamClose, { id: this.id }).catch(the_error)
    if (reply instanceof Error) throw reply
  }
}
