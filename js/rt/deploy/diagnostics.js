import { Response } from '../net/response.js'
import { authenticate, capAllows, normalizeKeySet, scopeAllows } from './auth.js'
import { create } from '../probe/index.js'
import { json } from '../probe/envelope.js'

const KIND = 'x-jsrex-kind'
const PROBE = 'probe'
const CAP = 'diag'
const DEFAULT_TTL = 60_000
const MAX_TTL = 5 * 60_000
const MAX_BODY = 8 * 1024

const the_error = (error) => error
const noop = () => {}
const message_of = (error) => (error instanceof Error ? error.message : String(error))

const unauthorized = () => json({ error: 'unauthorized' }, 401)
const forbidden = (why = 'forbidden') => json({ error: why }, 403)
const bad = (why) => json({ error: why }, 400)
const missing = () => json({ error: 'not found' }, 404)

const auth_config = (options) => ({
  keys: normalizeKeySet(options.keys),
  keysOnly: options.keys != null,
  validate: options.validate,
  token: options.token ?? '',
  issuer: options.issuer ?? 'jsrex',
  audience: options.audience,
  leeway: options.leeway,
  maxTtl: options.maxTtl,
  now: typeof options.now === 'function' ? options.now : Date.now,
})

const ttl_of = (value) => {
  const ttl = Number(value)
  if (!Number.isFinite(ttl) || ttl <= 0) return DEFAULT_TTL
  return Math.min(MAX_TTL, Math.floor(ttl))
}

const body_of = async (request) => {
  const text = await request.text()
  if (text.length > MAX_BODY) return new Error('body too large')
  return Promise.resolve()
    .then(() => JSON.parse(text))
    .catch(the_error)
}

const path_of = (request) => {
  const url = new URL(request.url, 'http://node')
  return url.searchParams.get('path')
}

/**
 * The probe control plane: authenticate, authorize `diag`, build one temporary
 * probe, mount it, and return only its random path. `DELETE` revokes it early.
 *
 * This is not a standing observation endpoint. Without a signed request there
 * is nothing to call, and the route the request mounts is gone once consumed.
 */
export function diagnostics(options = {}) {
  const { apps, routes, metrics = null, inspect = null, started = Date.now(), onProbe = null } = options
  const now = typeof options.now === 'function' ? options.now : Date.now
  const auth = auth_config(options)
  const live = new Map()
  const server_of = () => (typeof options.server === 'function' ? options.server() : options.server)
  const face = () => ({ apps, routes, metrics, inspect, started, now, server: server_of() })

  const open = async (request, principal) => {
    const body = await body_of(request)
    if (body instanceof Error) return bad('body must be JSON')
    if (String(request.headers.get(KIND) ?? '').toLowerCase() !== PROBE) return bad('expected a probe request')
    const name = typeof body.probe === 'string' ? body.probe : 'status'
    if (name === 'debug' && !can_debug(inspect)) return json({ error: 'no live inspector' }, 501)
    const app = typeof body.app === 'string' ? body.app : null
    if (app !== null && !scopeAllows(principal, app)) return forbidden('app is outside the token scope')
    sweep(live)
    const created = build(name, face(), { ttl: ttl_of(body.ttl), app, once: body.once !== false })
    created.mount(routes)
    live.set(created.path, created)
    await record(onProbe, { principal, probe: name, path: created.path, action: 'open' })
    return json({ probe: name, path: created.path, expires: created.expires })
  }

  const revoke = async (request, principal) => {
    sweep(live)
    const path = path_of(request)
    const created = path === null ? undefined : live.get(path)
    if (created === undefined) return missing()
    created.close()
    live.delete(path)
    await record(onProbe, { principal, probe: 'probe', path, action: 'close' })
    return new Response(null, { status: 204 })
  }

  const route = async (request) => {
    const principal = await authenticate(request, auth)
    if (principal === null) return unauthorized()
    if (!capAllows(principal, CAP)) return forbidden('missing diag capability')
    if (request.method === 'POST') return open(request, principal)
    if (request.method === 'DELETE') return revoke(request, principal)
    return new Response(null, { status: 405 })
  }

  const handler = (request) => route(request).catch((error) => json({ error: message_of(error) }, 500))
  return Object.assign(handler, {
    close: () => {
      for (const created of live.values()) created.close()
      live.clear()
    },
    list: () => [...live.keys()],
    get: (path) => live.get(path),
  })
}

const build = (name, face, { ttl, app, once }) => create(name, { ...face, ttl, app, once })

const can_debug = (inspect) =>
  typeof inspect?.open === 'function' && (typeof inspect.available !== 'function' || inspect.available() === true)

const sweep = (live) => {
  for (const [path, created] of live) if (created.gone()) live.delete(path)
}

const record = (onProbe, event) => {
  if (typeof onProbe !== 'function') return Promise.resolve()
  return Promise.resolve()
    .then(() => onProbe(event))
    .catch(noop)
}
