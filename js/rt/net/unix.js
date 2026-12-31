// rt:net Unix stream socket — jsrex owns the descriptor and io_uring does the
// message I/O, including SCM_RIGHTS descriptor passing.
//
//   const sock = await unix.connect({ path: '/run/user/1000/bus' })
//   await sock.sendmsg(bytes, [fd])
//   const { data, fds } = await sock.recvmsg({ timeout: 1000 })
//   await sock.close()
//
// `data` is a zero-copy view; `fds` are descriptors owned by the caller (close
// with `sock.closeFd(fd)`). `recvmsg` resolves `null` at EOF.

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

const timeout_ms = (options) => {
  const value = options?.timeout
  if (value === undefined || value === null) return undefined
  return Math.max(0, Math.ceil(Number(value) || 0))
}

const timeout_error = (ms) =>
  Object.assign(new Error(`rt:net unix: operation timed out after ${ms} ms`), {
    name: 'TimeoutError',
    code: 'ETIMEDOUT',
  })

const map_error = (error, ms) => {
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

const discard = (reply) => {
  if (!reply) return
  for (const fd of reply.fds ?? []) close_fd_safe(fd)
  const core = coreBridge()
  if (reply.data && typeof core?.release === 'function') core.release(reply.data)
}

const connect_args = (address) => {
  if (typeof address === 'string') return { path: address }
  if (address && typeof address === 'object') {
    return { path: address.path, abstract: address.abstract }
  }
  return {}
}

const recv_args = (id, ms) =>
  ms === undefined ? { id } : { id, timeoutMs: ms }

const send_args = (id, bytes, fds, ms) =>
  ms === undefined ? { id, data: bytes, fds } : { id, data: bytes, fds, timeoutMs: ms }

/** A connected Unix stream socket. */
export class UnixSocket {
  constructor() {
    this.id = 0
    this.closed = false
  }

  /** Connect to a path string or `{ path }` / `{ abstract }` address. */
  async connect(address) {
    const reply = await native(OPS.unixConnect, connect_args(address))
    this.id = reply.id
    this.closed = false
    return this
  }

  /**
   * Send `data`, attaching `fds` with SCM_RIGHTS on the first write. Resolves
   * to the number of bytes written. `options`: `{ timeout, signal }`.
   */
  async sendmsg(data, fds = [], options = {}) {
    if (this.closed) throw new Error('rt:net unix: socket is closed')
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
   * `{ timeout, signal }`. A timeout leaves the socket usable.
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

/** Unix stream sockets: `const sock = await unix.connect(pathOrAddress)`. */
export const unix = {
  connect: (address) => new UnixSocket().connect(address),
  closeFd: (fd) => native(OPS.unixCloseFd, Number(fd)),
}
