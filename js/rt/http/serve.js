// rt:http serve — bind HTTPS (or delegate plaintext to rt:net).

import { signal } from '../signals.js'
import { serve as netServe } from '../net.js'
import { adoptServerSocket } from '../net/socket.js'
import { native, OPS } from './bridge.js'
import { normalizeServeConfig } from './config.js'
import { identitySpec, normalizeTls } from './tls.js'
import { servers } from './servers.js'
import { WS } from './socket.js'

const SET_IDENTITIES = 'op_http_set_identities'
const ADOPTED_WAIT = 'op_http_adopted_wait'

const copyIdentity = (identity) => ({ ...identity, names: [...identity.names] })

const normalizeIdentities = (identities) => {
  if (!Array.isArray(identities)) {
    throw new TypeError('rt:http: setIdentities(identities): identities must be an array')
  }
  return identities.map((entry) => {
    const identity = identitySpec(entry, 'identity')
    if (identity.names.length === 0) throw new TypeError('rt:http: an SNI identity needs at least one name')
    return identity
  })
}

const serverEntry = (id, handler) => ({
  id,
  handler,
  connectionCount: signal(0),
  outstanding: [],
  dispatchBuffer: new Uint8Array(64 * 1024),
  lastConnections: -1,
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

const serverHandle = (id, port, entry, extra = {}) => ({
  id,
  port,
  connectionCount: entry.connectionCount,
  passConnection(connId, channel) {
    return entry.passConnection(connId, channel)
  },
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
  ...extra,
})

const bindId = (bound, fallbackPort) => [
  typeof bound === 'object' && bound !== null ? bound.id : bound,
  typeof bound === 'object' && bound !== null ? bound.port : fallbackPort,
]

function bindCleartext(cfg, handler) {
  const bound = native(OPS.serve, {
    host: cfg.host,
    port: cfg.port,
    backlog: cfg.backlog,
    reusePort: cfg.reusePort,
    h2c: true,
  })
  const [id, port] = bindId(bound, cfg.port ?? 0)
  const entry = serverEntry(id, handler)
  servers.set(id, entry)
  return serverHandle(id, port, entry)
}

/**
 * Bind an HTTPS (or, absent `tls`, plain HTTP) server.
 *
 * `handler(request) -> Response`. With `tls` the listener speaks TLS over the
 * io_uring reactor (ADR-0001); `{ h2c: true }` binds a cleartext listener that
 * speaks prior-knowledge h2c with an HTTP/1.1 fallback; otherwise it delegates
 * to `rt:net`. Identities are inline (`{ cert, key }`) or file-backed
 * (`{ names, certPath, keyPath }`), selected by SNI (exact or wildcard);
 * `{ reload: true }` auto-watches file-backed paths. `{ adoptTls: channel }`
 * binds no listener and serves state-plane connections handed in over that
 * channel. The handle is driven by rt-core's once-per-tick `__flushHttp`.
 */
export function serve(config, handler) {
  if (typeof handler !== 'function') {
    throw new TypeError('serve(config, handler): handler must be a function')
  }
  const cfg = normalizeServeConfig(config)
  if (cfg.h2c && !cfg.tls) return bindCleartext(cfg, handler)
  if (!cfg.tls && !cfg.adoptTls) return netServe(config, handler)

  // An adopt-only server never handshakes: adopted connections carry their own
  // TLS state, so no identity is required.
  const tls = cfg.tls ? normalizeTls(cfg.tls) : { identities: [], default: null, reload: false }
  const bound = native(OPS.serve, {
    host: cfg.host,
    port: cfg.adoptTls ? 0 : cfg.port,
    backlog: cfg.backlog,
    reusePort: cfg.reusePort,
    cert: tls.default ? tls.default.cert : undefined,
    key: tls.default ? tls.default.key : undefined,
    certPath: tls.default ? tls.default.certPath : undefined,
    keyPath: tls.default ? tls.default.keyPath : undefined,
    identities: tls.identities,
    clientCa: tls.clientCa,
    clientCaPath: tls.clientCaPath,
    clientAuth: tls.clientAuth,
    reload: cfg.reload || tls.reload,
    adoptTls: cfg.adoptTls || undefined,
  })
  const [id, port] = bindId(bound, cfg.port ?? 0)
  const entry = serverEntry(id, handler)
  servers.set(id, entry)
  let current = tls.identities.map(copyIdentity)
  return serverHandle(id, port, entry, {
    reload() {
      return native(OPS.reload, id)
    },
    /** Atomically replace the SNI identities; the next handshake sees them. */
    setIdentities(identities) {
      const next = normalizeIdentities(identities)
      native(SET_IDENTITIES, id, next)
      current = next
      return current.map(copyIdentity)
    },
    identities() {
      return current.map(copyIdentity)
    },
  })
}
