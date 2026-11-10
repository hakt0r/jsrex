// rt:net router — routes match in registration order and the first match wins.

import { Response } from './response.js'
import { proxy } from './proxy.js'

const TEXT_HEADERS = { 'content-type': 'text/plain; charset=utf-8' }
const HOST_WILDCARD = '*'
const GET_METHODS = new Set(['GET', 'HEAD'])

const not_found = () => new Response('not found\n', { status: 404, headers: TEXT_HEADERS })
const internal_error = () => new Response('internal error\n', { status: 500, headers: TEXT_HEADERS })

export function router() {
  const state = { routes: [], fallback: not_found }
  const api = {
    host: (pattern, handler) => (add_host(state, pattern, handler), api),
    get: (pattern, handler, options) => (route(state, 'GET', pattern, handler, options), api),
    post: (pattern, handler, options) => (route(state, 'POST', pattern, handler, options), api),
    put: (pattern, handler, options) => (route(state, 'PUT', pattern, handler, options), api),
    patch: (pattern, handler, options) => (route(state, 'PATCH', pattern, handler, options), api),
    delete: (pattern, handler, options) => (route(state, 'DELETE', pattern, handler, options), api),
    head: (pattern, handler, options) => (route(state, 'HEAD', pattern, handler, options), api),
    path: (pattern, handler) => (add_path(state, pattern, handler), api),
    match: (pattern, handler) => (add_match(state, pattern, handler), api),
    mount: (prefix, handler) => (add_mount(state, prefix, handler), api),
    remove: (pattern) => (remove_routes(state, pattern), api),
    unmount: (pattern) => (remove_routes(state, pattern), api),
    proxy: (pattern, target, options) => (add_host(state, pattern, proxy(target, options)), api),
    fallback: (handler) => ((state.fallback = handler), api),
    handler: (request) => dispatch(state, request),
  }
  return api
}

const add_host = (state, pattern, handler) => {
  state.routes.push({ kind: 'host', pattern, handler })
}

const route = (state, method, pattern, handler, options = {}) => {
  const methods = method === 'GET' ? GET_METHODS : new Set([method])
  insert(state, { kind: 'method', methods, pattern, handler }, options)
}

const insert = (state, registered, options) => {
  if (options.first === true) state.routes.unshift(registered)
  else state.routes.push(registered)
}

const add_path = (state, pattern, handler) => {
  state.routes.push({ kind: 'path', pattern, handler })
}

const add_match = (state, pattern, handler) => {
  const compiled = compile_match(pattern)
  state.routes.push({ kind: 'match', regex: compiled.regex, names: compiled.names, handler })
}

const add_mount = (state, prefix, handler) => {
  state.routes.push({ kind: 'mount', prefix: trim_slash(prefix), handler })
}

const route_key = (registered) => registered.pattern ?? registered.prefix

const remove_routes = (state, pattern) => {
  const key = String(pattern)
  state.routes = state.routes.filter((registered) => route_key(registered) !== key)
}

const dispatch = async (state, request) => {
  const url = new URL(request.url, 'http://jsrex.local')
  const host = host_of(request, url)
  const path = url.pathname
  for (const registered of state.routes) {
    const params = match_route(registered, request.method, host, path)
    if (params === null) continue
    return invoke(registered.handler, request, { host, path, params })
  }
  return invoke(state.fallback, request, { host, path, params: {} })
}

const match_route = (registered, method, host, path) => {
  switch (registered.kind) {
    case 'host': return host_matches(registered.pattern, host) ? {} : null
    case 'method': return registered.methods.has(method) && path_matches(registered.pattern, path) ? {} : null
    case 'path': return path_matches(registered.pattern, path) ? {} : null
    case 'mount': return mount_matches(registered.prefix, path) ? {} : null
    default: return match_params(registered, path)
  }
}

const invoke = (handler, request, ctx) =>
  Promise.resolve().then(() => handler(request, ctx)).catch(internal_error)

const host_of = (request, url) => normalize_host(request.headers.get('host') ?? url.host)

const normalize_host = (value) =>
  String(value).trim().toLowerCase().replace(/:\d+$/, '').replace(/\.$/, '')

const host_matches = (pattern, host) => {
  if (pattern === HOST_WILDCARD) return true
  const normalized = normalize_host(pattern)
  if (normalized.startsWith('*.')) return host.endsWith(normalized.slice(1))
  return host === normalized
}

const path_matches = (pattern, path) =>
  pattern.endsWith('*') ? path.startsWith(pattern.slice(0, -1)) : path === pattern

const mount_matches = (prefix, path) =>
  prefix === '' || path === prefix || path.startsWith(prefix + '/')

const match_params = (registered, path) => {
  const found = registered.regex.exec(path)
  if (found === null) return null
  const params = {}
  for (let i = 0; i < registered.names.length; i++) {
    params[registered.names[i]] = decode_segment(found[i + 1])
  }
  return params
}

const compile_match = (pattern) => {
  const names = []
  const segments = pattern.split('/')
  const parts = segments.map((segment, index) => segment_source(segment, index === segments.length - 1, names))
  return { regex: new RegExp('^' + parts.join('/') + '$'), names }
}

const segment_source = (segment, last, names) => {
  if (last && segment === HOST_WILDCARD) return '.*'
  if (!segment.startsWith(':')) return escape_regex(segment)
  names.push(segment.slice(1))
  return '([^/]+)'
}

const escape_regex = (value) => value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

const decode_segment = (value) => {
  const decoded = decode_uri(value)
  return decoded instanceof Error ? value : decoded
}

const decode_uri = (value) => {
  try {
    return decodeURIComponent(value)
  } catch (failure) {
    return failure
  }
}

const trim_slash = (value) => String(value).replace(/\/+$/, '')
