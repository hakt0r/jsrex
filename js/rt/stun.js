// rt:stun — STUN (RFC 5389/8489) and TURN (RFC 5766/8656).
//
//   import { stun, turn } from 'rt:stun'
//   const mapped = await stun.bind({ server: 'stun.example:3478' })
//   const server = await stun.serve({ port: 3478 })
//   const allocation = await turn.allocate({ server: 'turn.example:3478', username, password })
//   const channel = await allocation.channel(peer)
//   await channel.send('hello')
//   for await (const { data, from } of channel) console.log(from, data)
//
// Plain ESM, no build step. Reaches native code only through `core.op`
// (CONTRACTS §3); no fd or socket handle crosses the boundary. STUN is
// one-shot (a promise); the server keeps its own native loop, and TURN data is
// an async iterator. No EventEmitter.

const OPS = {
  bind: 'op_stun_bind',
  serve: 'op_stun_serve',
  serveRun: 'op_stun_serve_run',
  serveClose: 'op_stun_serve_close',
  allocate: 'op_turn_allocate',
  refresh: 'op_turn_refresh',
  permission: 'op_turn_create_permission',
  channelBind: 'op_turn_channel_bind',
  send: 'op_turn_send',
  recv: 'op_turn_recv',
  close: 'op_turn_close',
  turnServe: 'op_turn_serve',
  turnServeRun: 'op_turn_serve_run',
  turnServeClose: 'op_turn_serve_close',
}

const core = () => globalThis.core

const the_error = (e) => e

const text_encoder = () => (globalThis.__stunEncoder ??= new globalThis.TextEncoder())

const to_bytes = (data) => {
  if (typeof data === 'string') return text_encoder().encode(data)
  if (data instanceof Uint8Array) return data
  if (data instanceof ArrayBuffer) return new Uint8Array(data)
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  return text_encoder().encode(String(data))
}

const body_view = (ref) => (ref ? core().view(ref, true) : new Uint8Array(0))

const call = (op, ...args) => {
  const bridge = core()
  if (!bridge) return Promise.reject(new Error('rt:stun: core bridge is not installed'))
  return Promise.resolve().then(() => bridge.op(op, ...args))
}

const server_options = (options) => ({
  host: options.host,
  port: options.port ?? 3478,
  username: options.username,
  password: options.password,
  realm: options.realm,
  users: options.users ?? [],
  software: options.software,
  fingerprint: options.fingerprint,
})

/** One STUN binding server. */
class StunServer {
  constructor(id, port) {
    this.id = id
    this.port = port
    this.closed = false
  }

  close = () => {
    if (this.closed) return
    this.closed = true
    core().op(OPS.serveClose, this.id)
  }
}

/** Bind a STUN server; its requests are answered natively. */
export const serve = async (options = {}) => {
  const reply = await call(OPS.serve, server_options(options))
  call(OPS.serveRun, reply.id).catch(the_error)
  return new StunServer(reply.id, reply.port)
}

/** Exchange a binding request; resolves with the reflexive address. */
export const bind = async (options = {}) => {
  const reply = await call(OPS.bind, {
    server: options.server,
    username: options.username,
    password: options.password,
    timeoutMs: options.timeout,
    fingerprint: options.fingerprint,
  })
  return {
    mapped: reply.mapped,
    responseOrigin: reply.responseOrigin ?? null,
    otherAddress: reply.otherAddress ?? null,
    software: reply.software ?? null,
  }
}

/** A live TURN allocation. */
class TurnAllocation {
  constructor(reply) {
    this.id = reply.id
    this.relayed = reply.relayed
    this.mapped = reply.mapped
    this.lifetime = reply.lifetime
    this.closed = false
  }

  refresh = async (lifetime = 600) => {
    const reply = await call(OPS.refresh, { id: this.id, lifetime })
    this.lifetime = reply.lifetime
    return this.lifetime
  }

  createPermission = async (peer) => {
    await call(OPS.permission, { id: this.id, peer })
    return true
  }

  /** Bind a channel to `peer` and return its data surface. */
  channel = async (peer) => {
    const reply = await call(OPS.channelBind, { id: this.id, peer })
    return new TurnChannel(this, peer, reply.channel)
  }

  /** Send to `peer` (creating a permission on demand). */
  send = async (peer, data) => {
    await call(OPS.send, { id: this.id, peer, data: to_bytes(data) })
    return true
  }

  /** Await one relayed datagram as `{ data, from }`, or `null` once closed. */
  recv = async () => {
    if (this.closed) return null
    const reply = await call(OPS.recv, { id: this.id }).catch(the_error)
    if (reply instanceof Error) return null
    return { data: body_view(reply.data), from: reply.from }
  }

  /** Deallocate and drop the relay. */
  close = async () => {
    if (this.closed) return
    this.closed = true
    await this.refresh(0).catch(the_error)
    await call(OPS.close, { id: this.id }).catch(the_error)
  }
}

/** A TURN channel bound to one peer. */
class TurnChannel {
  constructor(allocation, peer, channel) {
    this.allocation = allocation
    this.peer = peer
    this.channel = channel
  }

  send = (data) => this.allocation.send(this.peer, data)

  recv = () => this.allocation.recv()

  async *[Symbol.asyncIterator]() {
    for (;;) {
      const packet = await this.recv()
      if (packet === null) return
      yield packet
    }
  }
}

/** One TURN server. */
class TurnServer {
  constructor(id, port) {
    this.id = id
    this.port = port
    this.closed = false
  }

  close = () => {
    if (this.closed) return
    this.closed = true
    core().op(OPS.turnServeClose, this.id)
  }
}

/** Bind a TURN server with long-term credentials. */
export const serveTurn = async (options = {}) => {
  const reply = await call(OPS.turnServe, {
    host: options.host,
    port: options.port ?? 3478,
    realm: options.realm,
    users: options.users ?? [],
    relayIp: options.relayIp,
    lifetimeSecs: options.lifetime,
    software: options.software,
    fingerprint: options.fingerprint,
  })
  call(OPS.turnServeRun, reply.id).catch(the_error)
  return new TurnServer(reply.id, reply.port)
}

/** Allocate a UDP relay with long-term credentials. */
export const allocate = async (options = {}) => {
  const reply = await call(OPS.allocate, {
    server: options.server,
    username: options.username,
    password: options.password,
    timeoutMs: options.timeout,
    fingerprint: options.fingerprint,
  })
  return new TurnAllocation(reply)
}

export const stun = { bind, serve }
export const turn = { allocate, serve: serveTurn }
export { StunServer, TurnAllocation, TurnChannel, TurnServer }
