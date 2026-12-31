// rt:net Unix datagram sockets: bind/send/recv with optional peer credentials.

import { coreBridge, OPS, native } from './bridge.js'
import { reasonError } from '../async/abort.js'
import { unix_address } from './unix-address.js'

const encoder = new TextEncoder()
const the_error = (e) => e
const noop = () => {}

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
  Object.assign(new Error(`rt:net unix dgram: operation timed out after ${ms} ms`), {
    name: 'TimeoutError',
    code: 'ETIMEDOUT',
  })

const map_error = (error, ms) => {
  if (ms !== undefined && error?.name === 'TimedOut') return timeout_error(ms)
  return error
}

const cancel_receive = (id) => {
  try {
    native(OPS.unixDgramCancel, id)
  } catch (error) {
    noop()
  }
}

const from_of = (from) => {
  if (!from) return null
  if (from.path !== undefined && from.path !== null) return { path: from.path }
  if (from.abstract !== undefined && from.abstract !== null) return { abstract: from.abstract }
  return null
}

/** A bound Unix datagram socket. */
export class UnixDatagram {
  constructor() {
    this.id = 0
    this.fd = -1
    this.closed = true
    this.path = null
    this.abstract = null
  }

  /** Bind to a path/abstract address (or adopt an inherited fd). */
  async bind(address, options = {}) {
    const fields = unix_address(address, { fd: true })
    const args = { ...fields, mode: options.mode, passCred: options.passCred === true }
    if (options.fd !== undefined && options.fd !== null) args.fd = Number(options.fd)
    const reply = await Promise.resolve()
      .then(() => native(OPS.unixDgramBind, args))
      .catch(the_error)
    if (reply instanceof Error) throw reply
    this.id = reply.id
    this.fd = typeof reply.fd === 'number' ? reply.fd : -1
    this.path = reply.path ?? null
    this.abstract = reply.abstract ?? null
    this.closed = false
    return this
  }

  /** Send `data` to `to` (address string, `{ path }` or `{ abstract }`). */
  async send(data, to, options = {}) {
    if (this.closed) throw new Error('rt:net unix dgram: socket is closed')
    const signal = options?.signal ?? null
    if (signal?.aborted) throw reasonError(signal)
    const bytes = toBytes(data)
    const ms = timeout_ms(options)
    const args = { id: this.id, data: bytes, ...unix_address(to) }
    if (ms !== undefined) args.timeoutMs = ms
    const reply = await native(OPS.unixDgramSend, args).catch(the_error)
    if (reply instanceof Error) throw map_error(reply, ms)
    return reply.n
  }

  /**
   * Receive one datagram as `{ data, from, cred }`, or `null` (closed or
   * `timeout: 0` with nothing ready). `timeout: 0` never blocks.
   */
  async recv(options = {}) {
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
    const args = ms === undefined ? { id: this.id } : { id: this.id, timeoutMs: ms }
    const reply = await native(OPS.unixDgramRecv, args).catch(the_error)
    signal?.removeEventListener('abort', on_abort)
    if (aborted) {
      if (!(reply instanceof Error) && reply) {
        const core = coreBridge()
        if (reply.data && typeof core?.release === 'function') core.release(reply.data)
      }
      throw reasonError(signal)
    }
    if (reply instanceof Error) throw map_error(reply, ms)
    if (reply === null || reply === undefined) return null
    const core = coreBridge()
    const data =
      reply.data && typeof core?.view === 'function'
        ? core.view(reply.data, true)
        : new Uint8Array(0)
    return { data, from: from_of(reply.from), cred: reply.cred ?? null }
  }

  /** Close the socket and cancel any pending receive. */
  async close() {
    if (this.closed) return
    this.closed = true
    const reply = await native(OPS.unixDgramClose, { id: this.id }).catch(the_error)
    if (reply instanceof Error) throw reply
  }
}
