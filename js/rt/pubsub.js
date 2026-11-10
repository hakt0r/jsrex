// rt:pubsub — a WebSocket query/response and topic fan-out layer.
//
//   const bus = createPubSub({ label: 'app', version: 1 })
//   bus.register({ 'thing.get': ({ params }) => data })
//   bus.setSubscriptionGuard((socket, topic) => allowed(socket, topic))
//   app.websocket = bus.serveSocket
//
// Wire contract:
//   { type: 'query', id, method, params } -> { type: 'response', id, result | error }
//   { type: 'subscribe' | 'unsubscribe', params: { topic } }
//   { type: 'sub:event', topic, data }
//
// A socket's `incoming_subs` is the server-side registry; `serveSocket` releases
// them when the connection ends. This is a per-app fan-out, not `rt:bus` (which
// shares bytes across runtimes in one arena).

const parse = (raw) => {
  try {
    return JSON.parse(raw)
  } catch {
    return null
  }
}

const message_of = (error) => (typeof error === 'string' ? error : error?.message ?? 'request failed')
const to_error = (error) => error

export const createPubSub = ({ label = 'pubsub', version = 1 } = {}) => {
  const topics = new Map()
  const queries = { ping: () => ({ ok: true }) }
  const guard = { allow: null }
  const hooks = { start: null, stop: null }

  const log = (message, error) => console.error(`${label}: ${message}`, error?.message ?? error)

  const send = (socket, message) => {
    if (socket.closed === true) return
    socket.send(JSON.stringify(message)).catch((error) => log('send failed', error))
  }

  const notify = (topic, callback, data) => {
    try {
      callback(data)
    } catch (error) {
      log(`topic ${topic} failed`, error)
    }
  }

  const fire = (hook, topic) => {
    if (typeof hook !== 'function') return
    try {
      const result = hook(topic)
      if (typeof result?.catch === 'function') result.catch((error) => log(`topic ${topic} hook failed`, error))
    } catch (error) {
      log(`topic ${topic} hook failed`, error)
    }
  }

  const subscribe = (topic, callback) => {
    const callbacks = topics.get(topic) ?? new Set()
    callbacks.add(callback)
    topics.set(topic, callbacks)
    if (callbacks.size === 1) fire(hooks.start, topic)
    return () => {
      callbacks.delete(callback)
      if (callbacks.size > 0) return
      topics.delete(topic)
      fire(hooks.stop, topic)
    }
  }

  const publish = (topic, data) => {
    const callbacks = topics.get(topic)
    if (callbacks === undefined) return 0
    for (const callback of callbacks) notify(topic, callback, data)
    return callbacks.size
  }

  const subscriberCount = (topic) => topics.get(topic)?.size ?? 0

  const handleQuery = async ({ socket, id, method, params }) => {
    const handler = queries[method]
    if (handler === undefined) return send(socket, { type: 'response', id, error: `unknown method: ${method}` })
    const result = await Promise.resolve()
      .then(() => handler({ socket, method, id, params: params ?? {} }))
      .catch(to_error)
    if (result instanceof Error) return send(socket, { type: 'response', id, error: message_of(result) })
    send(socket, { type: 'response', id, result })
  }

  const allowed = async (socket, topic) => {
    if (guard.allow === null) return true
    return (await guard.allow(socket, topic)) === true
  }

  queries.subscribe = async ({ socket, params }) => {
    const topic = String(params?.topic ?? '')
    if (topic === '') throw new Error('topic required')
    if (!(await allowed(socket, topic))) throw new Error('forbidden topic')
    socket.incoming_subs ??= {}
    if (socket.incoming_subs[topic] !== undefined) return { ok: true }
    socket.incoming_subs[topic] = subscribe(topic, (data) => send(socket, { type: 'sub:event', topic, data }))
    return { ok: true }
  }

  queries.unsubscribe = async ({ socket, params }) => {
    const topic = String(params?.topic ?? '')
    socket.incoming_subs?.[topic]?.()
    delete socket.incoming_subs?.[topic]
    return { ok: true }
  }

  const handle = async (socket, raw) => {
    const message = parse(raw)
    if (message === null) return
    if (message.type === 'query') return handleQuery({ socket, ...message })
  }

  const serveSocket = async (socket) => {
    socket.incoming_subs ??= {}
    try {
      send(socket, { type: 'hello', version })
      for await (const frame of socket.frames()) {
        if (frame.type === 'text') await handle(socket, frame.data)
      }
    } finally {
      for (const unsubscribe of Object.values(socket.incoming_subs)) unsubscribe()
      socket.incoming_subs = {}
    }
  }

  const register = (table) => Object.assign(queries, table)

  const setSubscriptionGuard = (fn) => {
    guard.allow = typeof fn === 'function' ? fn : null
  }

  const setTopicHooks = ({ start, stop } = {}) => {
    hooks.start = start ?? null
    hooks.stop = stop ?? null
  }

  return {
    queries,
    register,
    setSubscriptionGuard,
    setTopicHooks,
    publish,
    subscribe,
    subscriberCount,
    send,
    handle,
    serveSocket,
  }
}
