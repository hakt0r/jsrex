// rt:net UDP — a first-class datagram socket.
//
//   const sock = await udp.bind({ port: 0 })
//   await sock.send('ping', { host: '127.0.0.1', port: 9000 })
//   for await (const [data, from] of sock) console.log(from, data)
//   sock.close()
//
// The runtime model, like every native source here: a one-shot is a promise
// (`send`, `connect`), a stream is an async iterator (`for await`). No
// `EventEmitter`, no callbacks (contracts.md §3). `data` is a zero-copy
// `Uint8Array` view over the receive arena; `from` is `{ host, port }`.
//
// Handoff (ADR-0007): `sock.pass('chan')` moves the bound descriptor to a peer
// runtime; there `await udp.adopt('chan')` resolves once it arrives.

import { coreBridge, OPS, native } from './bridge.js'

const encoder = new TextEncoder()

const the_error = (e) => e

const toBytes = (data) =>
  typeof data === 'string'
    ? encoder.encode(data)
    : data instanceof ArrayBuffer
      ? new Uint8Array(data)
      : data

/** A bound UDP socket. */
export class UdpSocket {
  constructor() {
    this.id = 0
    this.localPort = 0
    this.closed = false
  }

  /** Bind the socket; `port: 0` picks an ephemeral port. Resolves to the socket. */
  async bind(options = {}) {
    const reply = await native(OPS.udpBind, {
      host: options.host,
      port: options.port ?? 0,
      reuseAddr: options.reuseAddr ?? false,
    })
    this.id = reply.id
    this.localPort = reply.port
    return this
  }

  /** Connect to a peer so `send(data)` needs no destination. */
  async connect(options = {}) {
    await native(OPS.udpConnect, { id: this.id, host: options.host, port: options.port })
    return this
  }

  /** Send `data`; `to` is `{ host, port }` (omit it on a connected socket). */
  async send(data, to) {
    const bytes = toBytes(data)
    if (to) return native(OPS.udpSend, { id: this.id, host: to.host, port: to.port, data: bytes })
    return native(OPS.udpSend, { id: this.id, data: bytes })
  }

  /** Await one datagram as `[data, from]`, or `null` once the socket closes. */
  async recv() {
    if (this.closed) return null
    const core = coreBridge()
    const reply = await native(OPS.udpRecv, { id: this.id }).catch(the_error)
    if (reply instanceof Error || reply == null) return null
    return [core.view(reply.data, true), reply.from]
  }

  /** Iterate datagrams until the socket closes. */
  async *[Symbol.asyncIterator]() {
    for (;;) {
      const packet = await this.recv()
      if (packet === null) return
      yield packet
    }
  }

  /**
   * Pass the bound socket to another runtime; this id becomes invalid. Throws
   * when the socket is already closed or passed.
   */
  pass(channel) {
    if (this.closed) throw new Error('rt:net udp: socket is already closed')
    native(OPS.udpHandoff, this.id, channel)
    this.closed = true
  }

  /** Close the socket; a pending `recv` resolves to `null`. */
  close() {
    if (this.closed) return
    this.closed = true
    native(OPS.udpClose, { id: this.id })
  }
}

/** Bind a UDP socket: `const sock = await udp.bind({ port: 0 })`. */
export const udp = {
  bind: (options) => new UdpSocket().bind(options),

  /**
   * Adopt a socket passed on `channel`. Resolves to `UdpSocket`, or `null` when
   * `options.timeout` (milliseconds) elapses first.
   */
  async adopt(channel, options = {}) {
    const reply = await native(OPS.udpAdopt, { channel, timeoutMs: options.timeout })
    if (reply == null) return null
    const socket = new UdpSocket()
    socket.id = reply.id
    socket.localPort = reply.port
    return socket
  },
}
