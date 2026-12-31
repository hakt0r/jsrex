import { unix, tcp } from 'rt:net'
import { FD, waitAny } from 'rt:os'
import { concat, packet_bytes, parse_event } from './wire.js'

const SEND_BYTES = 1 << 20
const HEADER_BYTES = 32
const RECV_TIMEOUT_MS = 200
const RECV_DEADLINE_MS = 5000
const SEND_TIMEOUT_MS = 5000
const PUMP_BUDGET = 64
const CLOSED = 'x11: the server closed the connection'
const WATCH_EVENTS = FD.READABLE | FD.HANGUP | FD.ERROR

const the_error = (error) => error
const the_null = () => null
const the_noop = () => {}

const is_timeout = (error) =>
  error instanceof Error && (error.name === 'TimeoutError' || error.name === 'TimedOut' || error.code === 'ETIMEDOUT')

const is_stream = (made) =>
  made !== null && typeof made === 'object' &&
  typeof made.sendmsg === 'function' && typeof made.recvmsg === 'function'

const discard_fds = (socket, fds) => {
  for (const fd of Array.isArray(fds) ? fds : []) {
    if (!Number.isInteger(fd) || fd < 0) continue
    try {
      if (typeof socket.closeFd === 'function') socket.closeFd(fd)
    } catch {
      the_noop()
    }
  }
}

const copy_data = (data) => {
  if (data === null || data === undefined) return new Uint8Array(0)
  const copy = data instanceof Uint8Array ? data.slice() : new Uint8Array(data)
  if (typeof data.release === 'function') data.release()
  return copy
}

const connect_label = (target) => {
  if (typeof target === 'string') return target
  if (target.socket) return target.socket
  if (target.abstract) return `@${target.abstract}`
  if (target.host !== undefined || target.port !== undefined) return `${target.host ?? '127.0.0.1'}:${target.port ?? 6000}`
  return 'target'
}

const connect_tcp = async (target, options) => {
  const host = target.host ?? '127.0.0.1'
  const port = target.port ?? 6000
  const adapter = options.tcp ?? tcp
  const connect = typeof options.tcp_connect === 'function' ? options.tcp_connect : adapter?.connect
  if (typeof connect !== 'function') {
    throw new Error('x11: TCP displays need a raw TCP connect adapter')
  }
  const made = await Promise.resolve()
    .then(() => connect.call(adapter, { host, port, timeout: options.timeout_ms }))
    .catch(the_error)
  if (made instanceof Error) throw new Error(`x11: tcp connect ${host}:${port} failed: ${made.message}`)
  if (!is_stream(made)) throw new Error(`x11: tcp connect ${host}:${port} returned no stream socket`)
  return made
}

const connect_target = async (target, options) => {
  if (typeof options.connect === 'function') {
    const made = await Promise.resolve().then(() => options.connect(target)).catch(the_error)
    if (made instanceof Error) throw made
    if (is_stream(made)) return made
    throw new Error('x11: connect must return a stream socket')
  }
  if (target && (target.host !== undefined || target.port !== undefined)) return connect_tcp(target, options)
  const adapter = options.unix ?? unix
  const address = typeof target === 'string'
    ? { path: target }
    : target && target.socket
    ? { path: target.socket }
    : target && target.abstract
    ? { abstract: target.abstract }
    : null
  if (address === null) throw new Error('x11: connect needs a unix socket or a TCP endpoint')
  const made = await Promise.resolve().then(() => adapter.connect(address)).catch(the_error)
  if (made instanceof Error) {
    throw new Error(`x11: connect ${connect_label(target)} failed: ${made.message}`)
  }
  if (!is_stream(made)) throw new Error(`x11: connect ${connect_label(target)} returned no stream socket`)
  return made
}

export const open_channel = async (target, options = {}) => {
  const socket = await connect_target(target, options)
  const fd = Number.isInteger(socket.fd) ? socket.fd : -1
  const recv_timeout_ms = options.recv_timeout_ms ?? RECV_TIMEOUT_MS
  const recv_deadline_ms = options.recv_deadline_ms ?? RECV_DEADLINE_MS
  const send_timeout_ms = options.send_timeout_ms ?? SEND_TIMEOUT_MS
  let pending = new Uint8Array(0)
  let stashed = []
  let ended = false
  let disposed = false

  const absorb = (message) => {
    const data = copy_data(message.data)
    discard_fds(socket, message.fds)
    if (data.length === 0) return false
    pending = concat([pending, data])
    return true
  }

  const receive = async (count) => {
    const deadline = Date.now() + recv_deadline_ms
    while (pending.length < count) {
      const left = deadline - Date.now()
      if (left <= 0) throw new Error(`${CLOSED}: no reply within ${recv_deadline_ms}ms`)
      const timeout = Math.max(1, Math.min(recv_timeout_ms, left))
      const message = await socket.recvmsg({ timeout }).catch(the_error)
      if (message instanceof Error) {
        if (is_timeout(message)) continue
        throw message
      }
      if (message === null || message === undefined) throw new Error(CLOSED)
      if (!absorb(message)) throw new Error(CLOSED)
    }
    const taken = pending.subarray(0, count)
    pending = pending.subarray(count)
    return taken
  }

  const read_packet = async () => {
    const head = await receive(HEADER_BYTES)
    const extra = packet_bytes(head) - HEADER_BYTES
    return extra === 0 ? head : concat([head, await receive(extra)])
  }

  const send = async (bytes, fds = []) => {
    let offset = 0
    let pending_fds = Array.isArray(fds) ? fds.slice() : []
    while (offset < bytes.length) {
      const chunk = bytes.subarray(offset, offset + SEND_BYTES)
      const written = await socket.sendmsg(chunk, pending_fds, { timeout: send_timeout_ms }).catch(the_error)
      if (written instanceof Error) {
        throw new Error(`x11: the server rejected the request: ${written.message}`)
      }
      if (!(written > 0)) throw new Error('x11: the server rejected the request')
      offset += written
      pending_fds = []
    }
  }

  const wait = async (ms = 0) => {
    if (ended) return false
    const ready = await waitAny([{ fd, events: WATCH_EVENTS }], { timeout: Math.max(0, Math.trunc(ms)) })
      .catch(the_null)
    return Array.isArray(ready) && ready.length > 0
  }

  const take_events = (parse_options) => {
    const events = stashed.map((packet) => parse_event(packet, parse_options))
    stashed = []
    while (pending.length >= HEADER_BYTES) {
      const total = packet_bytes(pending)
      if (pending.length < total) break
      events.push(parse_event(pending.subarray(0, total), parse_options))
      pending = pending.subarray(total)
    }
    return events
  }

  const pump = async (parse_options = {}) => {
    if (ended) return take_events(parse_options)
    for (let reads = 0; reads < PUMP_BUDGET; reads++) {
      const message = await socket.recvmsg({ timeout: 0 }).catch(the_error)
      if (message instanceof Error) {
        ended = true
        break
      }
      if (message === null || message === undefined) {
        const ready = await waitAny([{ fd, events: WATCH_EVENTS }], { timeout: 0 }).catch(the_null)
        if (Array.isArray(ready) && ready.length > 0 && (ready[0].events & (FD.HANGUP | FD.ERROR)) !== 0) {
          ended = true
        }
        break
      }
      if (!absorb(message)) {
        ended = true
        break
      }
    }
    return take_events(parse_options)
  }

  const stash = (packet) => { stashed.push(packet) }

  const close = () => {
    if (disposed) return Promise.resolve()
    disposed = true
    return Promise.resolve().then(() => socket.close()).catch(the_noop)
  }

  return { fd, send, receive, read_packet, pump, stash, wait, close, alive: () => !ended }
}
