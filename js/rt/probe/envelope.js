import { Response } from '../net/response.js'

const PREFIX = '/_probe'
const DEFAULT_TTL = 15_000
const JSON_HEADERS = { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' }
const TEXT_HEADERS = { 'content-type': 'text/plain; charset=utf-8' }

const message_of = (error) => (error instanceof Error ? error.message : String(error))

export const json = (data, status = 200) => new Response(JSON.stringify(data), { status, headers: JSON_HEADERS })
export const text = (body, status = 200) => new Response(body, { status, headers: TEXT_HEADERS })
export const not_found = () => text('not found\n', 404)

const random_hex = () => {
  const bytes = new Uint8Array(12)
  globalThis.crypto.getRandomValues(bytes)
  return [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('')
}


/**
 * A temporary route: mounted at a random path, answered for at most `ttl`, and
 * physically removed on the first read (`once`) or when the timer elapses.
 *
 * `route(request, ctx, meta)` may return a `Response` or a promise of one. A
 * synchronous response stays synchronous, so an upgrade can be answered in the
 * tick that produced it.
 */
export function incision(options = {}) {
  const { ttl = DEFAULT_TTL, once = true, now = Date.now, random = random_hex, prefix = PREFIX, route } = options
  const path = options.path ?? `${prefix}/${random()}`
  const created = now()
  const expires = created + Math.max(1, ttl)
  const state = { closed: false, target: null, timer: null }
  const gone = () => state.closed || now() >= expires
  const clear_timer = () => {
    if (state.timer === null) return
    clearTimeout(state.timer)
    state.timer = null
  }
  const unmount = () => {
    clear_timer()
    const routes = state.target
    state.target = null
    routes?.remove?.(path)
  }
  const close = () => {
    state.closed = true
    unmount()
  }
  const finish = (value) => {
    if (once) close()
    return value instanceof Error ? text(message_of(value) + '\n', 500) : value
  }
  const answer = (request, ctx) => {
    const meta = { path, created, expires }
    const value = route === undefined ? json({ probe: path, created, expires }) : route(request, ctx ?? {}, meta)
    return typeof value?.then === 'function' ? value.then(finish, finish) : finish(value)
  }
  const handler = (request, ctx) => {
    if (gone()) return not_found()
    return answer(request, ctx)
  }
  const mount = (routes) => {
    state.target = routes
    routes.get(path, handler, { first: true })
    state.timer = setTimeout(close, Math.max(0, expires - now()))
    state.timer?.unref?.()
    return api
  }
  const api = { path, created, expires, handler, mount, close, gone }
  return api
}

export const incise = (options) => incision(options)
