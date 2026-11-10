// rt:quic — HTTP/3 over the io_uring reactor (Track K).
//
//   import { serve, quicFetch } from 'rt:quic'
//
// Plain ESM, no build step. Reaches native code ONLY through `core.op` (CONTRACTS
// §3): no fd, pointer or socket the JS side must own. QUIC + HTTP/3 are driven by
// the runtime's own reactor (ADR-0004) — never a tokio socket.
//
// The server is a source ticked once per drain (`__flushQuic`, installed below;
// the loop glue calls it inside the tick's single `batch()`). A handler may return
// a value or a promise: the tick starts the work, and a promised response is
// submitted when it settles without blocking the connection's next request.

const OPS = {
  serve: 'op_quic_serve',
  dispatch: 'op_quic_dispatch',
  respond: 'op_quic_respond',
  connections: 'op_quic_connections',
  close: 'op_quic_close',
  setIdentities: 'op_quic_set_identities',
  fetch: 'op_quic_fetch',
}

const servers = new Map()

const core = () => globalThis.core

const text_encoder = () => (globalThis.__quicEncoder ??= new globalThis.TextEncoder())

const to_bytes = (body) => {
  if (body == null) return new Uint8Array(0)
  if (typeof body === 'string') return text_encoder().encode(body)
  if (body instanceof Uint8Array) return body
  if (body instanceof ArrayBuffer) return new Uint8Array(body)
  if (ArrayBuffer.isView(body)) return new Uint8Array(body.buffer, body.byteOffset, body.byteLength)
  return text_encoder().encode(String(body))
}

const header_pairs = (headers) => {
  if (!headers) return []
  if (headers instanceof globalThis.Headers) return [...headers.entries()]
  if (headers instanceof Map) return [...headers]
  if (Array.isArray(headers)) return headers
  return Object.entries(headers)
}

const EMPTY = new Uint8Array(0)

const body_view = (ref) => (ref ? core().view(ref, true) : EMPTY)

const to_request = (r) => ({
  id: r.id,
  method: r.method,
  url: r.url,
  headers: new globalThis.Headers(r.headers),
  body: body_view(r.bodyRef),
})

const arena_ref = (body) =>
  body instanceof Uint8Array && typeof body.arena === 'number'
    ? { arena: body.arena, offset: body.byteOffset, len: body.byteLength }
    : null

const body_fields = (body) => {
  const ref = arena_ref(body)
  if (ref !== null) return { bodyRef: ref }
  return { body: to_bytes(body) }
}

const to_descriptor = (id, value) => {
  if (value && typeof value === 'object' && !(value instanceof Uint8Array)) {
    const status = value.status ?? 200
    const headers = header_pairs(value.headers)
    return { id, status, headers, ...body_fields(value.body) }
  }
  return { id, status: 200, headers: [], ...body_fields(value) }
}

const is_thenable = (value) => value != null && typeof value.then === 'function'

const REQUEST_DEADLINE = 30_000
const GATEWAY_TIMEOUT = { status: 504, headers: {}, body: 'Gateway Timeout' }

let in_tick = false
const pending = new Map()

const release_body = (request) => {
  if (request.body === EMPTY) return
  request.body.release()
  request.body = EMPTY
}

const release_lost = (entry) => () => release_body(entry.request)

const answer = (entry, value) => guard(entry, () => respond_one(entry.server, entry.id, entry.request, value))

const fail = (entry, error) => guard(entry, () => fail_one(entry.server, entry.id, entry.request, error))

const guard = (entry, task) => {
  if (entry.settled) return
  entry.settled = true
  clearTimeout(entry.timer)
  Promise.resolve().then(task).catch(release_lost(entry))
}

const flush_server = (server) => {
  const batch = pending.get(server)
  if (batch == null) return
  pending.delete(server)
  submit_batch(server, batch)
}

const submit_batch = (server, batch) => {
  try {
    core().op(OPS.respond, server, batch.map((entry) => entry.descriptor))
  } finally {
    for (const entry of batch) release_body(entry.request)
  }
}

const drop_pending = (server) => {
  const batch = pending.get(server)
  if (batch == null) return
  pending.delete(server)
  for (const entry of batch) release_body(entry.request)
}

const flush_pending = () => {
  for (const server of [...pending.keys()]) flush_server(server)
}

const respond_one = (server, id, request, value) => {
  const descriptor = to_descriptor(id, value)
  const batch = pending.get(server)
  if (batch == null) pending.set(server, [{ descriptor, request }])
  else batch.push({ descriptor, request })
  if (!in_tick) flush_server(server)
}

const fail_one = (server, id, request, error) => {
  const message = error?.message ?? String(error)
  respond_one(server, id, request, { status: 500, headers: {}, body: message })
}

const dispatch_one = (server, handler, raw) => {
  const request = to_request(raw)
  const outcome = handler(request)
  if (!is_thenable(outcome)) return respond_one(server, raw.id, request, outcome)
  const entry = { server, id: raw.id, request, settled: false, timer: null }
  const expired = () => answer(entry, GATEWAY_TIMEOUT)
  entry.timer = setTimeout(expired, REQUEST_DEADLINE)
  entry.timer?.unref?.()
  outcome.then(
    (value) => answer(entry, value),
    (error) => fail(entry, error),
  )
}

export function serve(options, handler) {
  const args = { host: options.host, port: options.port ?? 0, cert: options.cert, key: options.key }
  if (options.maxConcurrentStreams != null) args.maxConcurrentStreams = options.maxConcurrentStreams
  if (options.idleTimeoutMs != null) args.idleTimeoutMs = options.idleTimeoutMs
  if (options.identities != null) args.identities = options.identities
  const { id, port } = core().op(OPS.serve, args)
  servers.set(id, handler)
  return {
    id,
    port,
    connectionCount: () => core().op(OPS.connections, id),
    setIdentities: (identities) => core().op(OPS.setIdentities, id, identities),
    close: () => {
      servers.delete(id)
      drop_pending(id)
      return core().op(OPS.close, id)
    },
  }
}

export function flushQuic() {
  in_tick = true
  try {
    for (const [id, handler] of servers) {
      const drained = core().op(OPS.dispatch, id)
      for (const raw of drained.requests) dispatch_one(id, handler, raw)
    }
  } finally {
    in_tick = false
  }
  flush_pending()
}

/**
 * Perform one HTTP/3 request and resolve with `{ status, headers, body }`.
 * `options.address` overrides the dial target; `options.serverName` the SNI name.
 * The server is **verified** by default (Mozilla roots, name checked): pass
 * `options.caPem` to trust a private CA, or `options.insecure: true` to accept
 * any certificate (loopback/self-signed dev). `options.timeoutMs` bounds the
 * request (default 30s).
 */
export async function quicFetch(url, options = {}) {
  const parsed = new globalThis.URL(url)
  const hostname = parsed.hostname
  const port = parsed.port ? Number(parsed.port) : 443
  const reply = await core().op(OPS.fetch, {
    address: options.address ?? hostname,
    port,
    target: url,
    method: options.method ?? 'GET',
    headers: header_pairs(options.headers),
    body: options.body != null ? to_bytes(options.body) : undefined,
    serverName: options.serverName ?? hostname,
    caPem: options.caPem,
    insecure: options.insecure === true,
    timeoutMs: options.timeoutMs,
  })
  return { status: reply.status, headers: new globalThis.Headers(reply.headers), body: body_view(reply.bodyRef) }
}

globalThis.__flushQuic = flushQuic
