import { readMemory, writeMemory } from 'rt:ffi'
import { resolve_shim } from './shim.js'
import { concat, packet_bytes, parse_event } from './wire.js'

const SEND_BYTES = 1 << 20
const RECV_BYTES = 1 << 16
const HEADER_BYTES = 32
const RECV_TIMEOUT_MS = 200
const RECV_DEADLINE_MS = 5000
const POLLIN = 1
const CLOSED = 'x11: the server closed the connection'

const the_noop = () => {}

const recover_buffers = async (shim, fd, pointers) => {
  for (const pointer of pointers) if (pointer !== null) await shim.free(pointer).catch(the_noop)
  await shim.close(fd).catch(the_noop)
}

const connect_target = async (shim, target, options) => {
  if (typeof options.connect === 'function') {
    const fd = await Promise.resolve().then(() => options.connect()).catch((error) => error)
    if (fd instanceof Error) throw fd
    if (fd >= 0) return fd
    throw new Error(`x11: connect failed: ${await shim.strerror(await shim.errno())}`)
  }
  if (typeof target === 'string') return connect_unix_target(shim, target)
  if (target.socket) return connect_unix_target(shim, target.socket)
  if (target.host !== undefined) {
    if (typeof shim.connect_tcp !== 'function') {
      throw new Error('x11: the shim has no connect_tcp for a TCP display')
    }
    const result = await Promise.resolve()
      .then(() => shim.connect_tcp({ host: target.host, port: target.port, timeout_ms: options.timeout_ms }))
      .catch((error) => error)
    if (result instanceof Error) throw result
    if (result < 0) {
      const errno = typeof shim.errno === 'function' ? await shim.errno() : -1
      const reason = typeof shim.strerror === 'function' ? await shim.strerror(errno) : `errno ${errno}`
      throw new Error(`x11: tcp connect ${target.host}:${target.port} failed: ${reason}`)
    }
    return result
  }
  throw new Error('x11: connect needs a unix socket or a TCP endpoint')
}

const connect_unix_target = async (shim, socket) => {
  const fd = await shim.connect_unix(socket)
  if (fd >= 0) return fd
  const errno = await shim.errno()
  const reason = await shim.strerror(errno)
  throw new Error(`x11: connect ${socket} failed: ${reason}`)
}

export const open_channel = async (target, shim = null, options = {}) => {
  const native = await resolve_shim(shim)
  if (native === null) throw new Error('x11: connect needs a native shim')
  const fd = await connect_target(native, target, options)
  let send_ptr = null
  let recv_ptr = null
  let poll_ptr = null
  try {
    send_ptr = await native.alloc(SEND_BYTES)
    recv_ptr = await native.alloc(RECV_BYTES)
    poll_ptr = await native.alloc(8)
  } catch (error) {
    await recover_buffers(native, fd, [send_ptr, recv_ptr, poll_ptr])
    throw error
  }
  await native.set_timeout(fd, options.recv_timeout_ms ?? RECV_TIMEOUT_MS)
  let pending = new Uint8Array(0)
  let stashed = []
  let ended = false
  let disposed = false

  // A blocking recv on the paint loop's own connection turns a slow server into
  // a frozen desktop, so every read is bounded and retried until a deadline.
  const receive = async (count) => {
    const deadline = Date.now() + (options.recv_deadline_ms ?? RECV_DEADLINE_MS)
    while (pending.length < count) {
      const got = await native.recv(fd, recv_ptr, RECV_BYTES)
      if (got === 0) throw new Error(CLOSED)
      if (got < 0) {
        if (Date.now() >= deadline) throw new Error(`${CLOSED}: no reply within ${options.recv_deadline_ms ?? RECV_DEADLINE_MS}ms`)
        continue
      }
      pending = concat([pending, await readMemory(recv_ptr, got)])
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

  const send = async (bytes) => {
    let offset = 0
    while (offset < bytes.length) {
      const chunk = bytes.subarray(offset, offset + SEND_BYTES)
      await writeMemory(send_ptr, chunk)
      let written = 0
      while (written < chunk.length) {
        const at = await native.ptr_offset(send_ptr, written)
        const count = await native.send(fd, at, chunk.length - written)
        if (count <= 0) throw new Error('x11: the server rejected the request')
        written += count
      }
      offset += chunk.length
    }
  }

  const poll_readable = async (ms = 0) => {
    const bytes = new Uint8Array(8)
    const view = new DataView(bytes.buffer)
    view.setInt32(0, fd, true)
    view.setInt16(4, POLLIN, true)
    await writeMemory(poll_ptr, bytes)
    const ready = await native.poll(poll_ptr, 1, Math.max(0, Math.trunc(ms))).catch(() => 0)
    return ready > 0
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

  // The paint loop must never block on the server: poll(2) with a zero timeout
  // gates every recv, and partial packets wait in the same buffer as read_packet.
  const pump = async (parse_options = {}) => {
    if (ended) return take_events(parse_options)
    if (!await poll_readable()) return take_events(parse_options)
    for (;;) {
      const got = await native.recv(fd, recv_ptr, RECV_BYTES).catch(() => -1)
      if (got === 0) {
        ended = true
        return take_events(parse_options)
      }
      if (got < 0) break
      pending = concat([pending, await readMemory(recv_ptr, got)])
      if (!await poll_readable()) break
    }
    return take_events(parse_options)
  }

  const stash = (packet) => { stashed.push(packet) }

  const close = () => {
    if (disposed) return Promise.resolve()
    disposed = true
    return Promise.all([
      native.close(fd).catch(the_noop),
      native.free(send_ptr).catch(the_noop),
      native.free(recv_ptr).catch(the_noop),
      native.free(poll_ptr).catch(the_noop),
    ])
  }

  return { shim: native, fd, send, receive, read_packet, pump, stash, wait: poll_readable, close, alive: () => !ended }
}
