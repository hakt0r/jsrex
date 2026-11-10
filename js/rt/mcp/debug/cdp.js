import { WebSocket } from '../../net/websocket.js'

const noop = () => {}

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

const settle = (state, message) => {
  const entry = state.pending.get(message.id)
  if (entry === undefined) return
  state.pending.delete(message.id)
  if (message.error) entry.reject(new Error(message.error.message ?? 'CDP error'))
  else entry.resolve(message.result ?? {})
}

const emit = (state, method, params) => {
  const listeners = state.listeners.get(method)
  if (listeners === undefined) return
  for (const listener of [...listeners]) listener(params)
}

const deliver = (state, message) => {
  if (message.id !== undefined) settle(state, message)
  else if (typeof message.method === 'string') emit(state, message.method, message.params)
}

const end = (state, reason) => {
  if (state.closed) return
  state.closed = true
  for (const entry of state.pending.values()) entry.reject(new Error(reason))
  state.pending.clear()
}

const pump = async (state, predicate, timeoutMs) => {
  if (predicate()) return
  const timer =
    timeoutMs > 0
      ? setTimeout(() => {
          state.timed_out = true
          state.socket.close().catch(noop)
        }, timeoutMs)
      : null
  try {
    while (!predicate()) {
      if (state.closed) throw new Error('the debugger connection closed')
      const frame = await state.socket.recv()
      if (frame.type === 'close') {
        end(state, 'the debugger connection closed')
        const detail = 'code ' + frame.code + (frame.reason ? ' (' + frame.reason + ')' : '')
        throw new Error('the debugger connection closed: ' + detail)
      }
      const message = parse(frame.data)
      if (message !== null) deliver(state, message)
    }
  } finally {
    if (timer !== null) clearTimeout(timer)
  }
}

const send = async (state, method, params, timeoutMs) => {
  if (state.closed) throw new Error('the debugger session is closed')
  const id = state.next++
  const reply = new Promise((resolve, reject) => state.pending.set(id, { resolve, reject }))
  reply.catch(noop)
  await state.socket.send(JSON.stringify({ id, method, params }))
  await pump(state, () => !state.pending.has(id), timeoutMs)
  return reply
}

const post = async (state, method, params) => {
  if (state.closed) throw new Error('the debugger session is closed')
  const id = state.next++
  const reply = new Promise((resolve, reject) => state.pending.set(id, { resolve, reject }))
  reply.catch(noop)
  await state.socket.send(JSON.stringify({ id, method, params }))
  return id
}

const on = (state, method, listener) => {
  const listeners = state.listeners.get(method) ?? []
  listeners.push(listener)
  state.listeners.set(method, listeners)
  return () => {
    const current = state.listeners.get(method) ?? []
    state.listeners.set(
      method,
      current.filter((entry) => entry !== listener),
    )
  }
}

const close = async (state) => {
  end(state, 'the debugger session was closed')
  await state.socket.close().catch(noop)
}

export const connect = async (url) => {
  const socket = new WebSocket(url)
  const state = {
    socket,
    next: 1,
    pending: new Map(),
    listeners: new Map(),
    closed: false,
    timed_out: false,
  }
  await socket.ready
  return {
    send: (method, params = {}, timeoutMs = 10_000) => send(state, method, params, timeoutMs),
    post: (method, params = {}) => post(state, method, params),
    pump: (predicate, timeoutMs) => pump(state, predicate, timeoutMs),
    on: (method, listener) => on(state, method, listener),
    close: () => close(state),
    timed_out: () => state.timed_out,
  }
}
