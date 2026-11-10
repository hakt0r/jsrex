// rt:net serve — bind an HTTP/1.1 server and wire the reactive handler.

import { signal } from '../signals.js'
import { Worker, isWorker, parentPort } from '../workers.js'
import { OPS, native } from './bridge.js'
import { servers } from './servers.js'
import { adoptServerSocket, wsOps } from './socket.js'

const WS = wsOps(OPS)
const ADOPTED_WAIT = 'op_net_adopted_wait'

const serverEntry = (id, handler) => ({
  id,
  handler,
  connectionCount: signal(0),
  sockets: new Map(),
  ops: WS,
  closed: false,
  passConnection(connId, channel) {
    const result = native(OPS.handoff, id, connId, String(channel))
    const socket = this.sockets.get(connId)
    if (socket) {
      this.sockets.delete(connId)
      socket._deliver('close', null, 1001, 'connection handed off')
    }
    return result
  },
})

const serverHandle = (id, port, entry) => ({
  id,
  port,
  connectionCount: entry.connectionCount,
  /** Move a live connection over `channel`; upgraded WebSockets use the state plane. */
  passConnection(connId, channel) {
    return entry.passConnection(connId, channel)
  },
  /** Yield `ServerWebSocket`s adopted in an already-upgraded state. */
  async *adopted(signal) {
    while (!entry.closed && !(signal?.aborted ?? false)) {
      const { ids, closed } = await native(ADOPTED_WAIT, id)
      for (const connId of ids) yield adoptServerSocket(entry, connId)
      if (closed) return
    }
  },
  close() {
    entry.closed = true
    servers.delete(id)
    return native(OPS.close, id)
  },
})

function normalizeServeConfig(config) {
  if (typeof config === 'number') return { host: '127.0.0.1', port: config }
  if (config && typeof config === 'object') {
    if (config.unix != null) return { unix: String(config.unix) }
    // Worker-side: serve connections handed in over a handoff channel.
    if (config.adopt != null) return { adopt: String(config.adopt) }
    return {
      host: config.host ?? '127.0.0.1',
      port: config.port ?? 0,
      backlog: config.backlog ?? 1024,
      // `reusePort: true` binds with SO_REUSEPORT so several runtimes/threads can
      // listen on the same addr:port and share the kernel's accept balancing.
      reusePort: config.reusePort === true,
      threads: config.threads ?? 1,
      // Acceptor-only: hand every accepted connection to a worker channel.
      passTo: config.passTo != null ? String(config.passTo) : null,
    }
  }
  throw new TypeError('serve(config, handler): config must be a port number or an object')
}

/** The handoff channel a `threads: N` pool uses, derived from the port so every
 * replica computes the same name without any shared/global state. */
function poolChannel(cfg) {
  return `jsrex-serve-${cfg.port}`
}

/**
 * Bind an HTTP/1.1 server. `handler(request) -> Response`.
 *
 * `config.reusePort: true` binds the listener with `SO_REUSEPORT`, so several
 * runtimes/threads (each calling `serve` on the same `host:port`) join one
 * kernel-balanced accept group — the scaling listener pool.
 *
 * `config.threads: N > 1` is the explicit, opt-in request for **N shared-nothing
 * worker runtimes**: this module is run again in N `Worker`s, each binding its
 * own `SO_REUSEPORT` listener and running `handler` in its own isolate, so the
 * handler runs in parallel across cores with no shared JS state (each worker has
 * its own signals, DB connections, etc.). Because a JS closure cannot cross
 * isolates, the only way to build the handler in each worker is to re-run the
 * module there — that is the documented meaning of `threads: N`, never a hidden
 * global. It happens only when you ask for it. `threads: 1` (the default) is the
 * plain single-threaded path: one handler runtime, one shared state.
 *
 * The returned handle exposes a `connectionCount` signal and `close()`. The
 * server itself is driven by rt-core, which calls `flushServers` once per loop
 * tick with the whole drained batch.
 */
export function serve(config, handler) {
  const cfg = normalizeServeConfig(config)
  const threads = cfg.threads ?? 1
  // A `passTo` acceptor has no handler (it never reads a request); everything
  // else requires one.
  if (cfg.passTo == null && threads <= 1 && typeof handler !== 'function') {
    throw new TypeError('serve(config, handler): handler must be a function')
  }
  if (threads > 1) return serveWithWorkers(cfg, handler)
  // Acceptor-only: hand every accepted connection to a worker channel, unread.
  if (cfg.passTo != null) {
    const { id, port } = native(OPS.serve, cfg)
    return {
      id,
      port,
      connectionCount: signal(0),
      close() {
        return native(OPS.close, id)
      },
    }
  }
  // An adopt-only server binds nothing; it serves connections a peer passes in.
  if (cfg.adopt != null) {
    const { id } = native(OPS.serve, cfg)
    const entry = serverEntry(id, handler)
    servers.set(id, entry)
    return serverHandle(id, 0, entry)
  }
  // `threads: 1` — the unchanged single-threaded, shared-state path.
  const { id, port } = native(OPS.serve, cfg)
  const entry = serverEntry(id, handler)
  servers.set(id, entry)
  return serverHandle(id, port, entry)
}

/**
 * `threads: N` — the accept fan-out and the N handler runtimes.
 *
 * On the main runtime, bind N native `SO_REUSEPORT` acceptor threads that hand
 * every accepted socket to a handoff channel, then spawn N `Worker`s of this
 * same module. In a worker (`isWorker()`), `serve` takes the `adopt` path below
 * instead: it binds no listener and serves the sockets the pool hands in. That
 * keeps the roles explicit — the pool only accepts, the workers only serve.
 */
function serveWithWorkers(cfg, handler) {
  const channel = poolChannel(cfg)
  if (isWorker()) return serve({ adopt: channel }, handler)
  const threads = cfg.threads ?? 1
  const { id, port } = native(OPS.serve, {
    host: cfg.host,
    port: cfg.port,
    threads,
    passTo: channel,
  })
  const entry = native('op_core_entry')
  if (!entry) throw new Error('rt:net: serve({ threads }) needs a module entry to replicate')
  const workers = []
  for (let i = 0; i < threads; i++) workers.push(new Worker(entry, { name: `jsrex-serve-${i}` }))
  return {
    id,
    port,
    connectionCount: signal(0),
    close() {
      for (const worker of workers) worker.terminate()
      return native(OPS.close, id)
    },
  }
}

/**
 * Worker-side: serve connections a parent hands in over the named channel. Each
 * adopted connection is a normal connection on an adopt-only server, so the
 * handler serves it exactly like a locally accepted one. Also installed as
 * `parentPort.adoptSocket` so worker code can call it from the worker surface.
 */
export function adoptSocket(channel, handler) {
  return serve({ adopt: String(channel) }, handler)
}

// The worker can reach adoption without importing rt:net itself.
if (parentPort) parentPort.adoptSocket = adoptSocket
