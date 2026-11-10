import { Response } from '../net/response.js'
import { Headers } from '../net/headers.js'
import { mkdir, writeFile } from '../io.js'
import { authenticate, scopeAllows } from './auth.js'
import { BundleError, parseBundle } from './bundle.js'
import { validateImportMap } from './importmap.js'
import { createAudit } from './audit.js'
import { createDeployGuard } from './guard.js'
import { createHostLocks } from './lock.js'
import { DEPLOY_PATH } from '../cloud/schema/constants.js'

const JSON_HEADERS = { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' }
const NO_STORE = { 'cache-control': 'no-store' }
const AUDITED_METHODS = new Set(['POST', 'DELETE'])
const FORWARD_HEADER = 'x-jsrex-forwarded'
const FORWARD_TRIED_HEADER = 'x-jsrex-forward-tried'
const FAILOVER_STATUSES = new Set([429, 502, 503, 504])
const FORWARDED_REQUEST_HEADERS = ['authorization', 'content-type']
const HOP_BY_HOP = new Set([
  'connection',
  'keep-alive',
  'proxy-authenticate',
  'proxy-authorization',
  'te',
  'trailer',
  'transfer-encoding',
  'upgrade',
])

const the_error = (error) => error
const unique = (values) => [...new Set(values)]

const not_owner = () => {
  const error = new Error('deploy: not owner')
  error.status = 503
  error.code = 'not_owner'
  return error
}

export function deploy(options = {}) {
  require_options(options)
  const config = build_config(options)
  return (request) => route(request, config).catch(failure_for(config))
}

const build_config = (options) => ({
  root: options.root,
  apps: options.apps,
  validate: options.validate,
  token: options.token ?? '',
  keys: normalize_keys(options.keys),
  keysOnly: options.keys != null,
  issuer: options.issuer ?? 'jsrex',
  audience: options.audience,
  leeway: options.leeway,
  maxTtl: options.maxTtl,
  limits: { maxBytes: options.maxBytes, maxFiles: options.maxFiles },
  guard: options.guard ?? createDeployGuard(options),
  locks: options.locks ?? createHostLocks(options.lockBackend),
  audit: createAudit(options.onDeploy),
  lease: options.lease ?? null,
  placement: options.placement ?? null,
  path: deploy_path(options.path),
  forward: options.forward ?? fetch,
  maxForwards: max_forwards(options.maxForwards, options.placement),
  certs: options.certs ?? null,
  now: typeof options.now === 'function' ? options.now : Date.now,
})

const deploy_path = (path) => {
  if (typeof path !== 'string' || path === '') return DEPLOY_PATH
  return path.startsWith('/') ? path : `/${path}`
}

const max_forwards = (value, placement) => {
  if (Number.isInteger(value) && value >= 0) return value
  return placement?.nodes?.length ?? 1
}

const normalize_keys = (keys) => {
  if (keys == null) return []
  const list = Array.isArray(keys) ? keys : Array.isArray(keys.keys) ? keys.keys : [keys]
  return list
}

const require_options = ({ root, apps, token, validate, keys }) => {
  if (typeof root !== 'string' || !root.startsWith('/')) throw new TypeError('deploy: root must be an absolute path')
  require_apps(apps)
  const has_keys = keys != null && normalize_keys(keys).length > 0
  if (typeof validate !== 'function' && (typeof token !== 'string' || token === '') && !has_keys) {
    throw new TypeError('deploy: a keys set, a token, or a validate function is required')
  }
}

const require_apps = (apps) => {
  const valid =
    typeof apps?.push === 'function' && typeof apps?.remove === 'function' && typeof apps?.list === 'function'
  if (!valid) throw new TypeError('deploy: apps must expose push, remove and list')
}

const route = async (request, config) => {
  const started = config.now()
  const principal = await authenticate(request, config)
  if (principal === null) return unauthorized()
  if (await config.guard.isRevoked(principal)) return unauthorized()
  const ready = await ensure_lease(config).catch(the_error)
  if (ready instanceof Error) return failure(config, ready)
  const event = { principal, host: null, version: null, status: 0, duration: 0 }
  const response = await Promise.resolve(dispatch(request, config, principal, event)).catch(failure_for(config))
  if (AUDITED_METHODS.has(request.method)) await record_audit(config, event, response, started)
  return response
}

const ensure_lease = async (config) => {
  if (config.lease == null || config.apps.leased === true) return
  if (config.apps.fenced === true) throw not_owner()
  if (typeof config.apps.acquireLease !== 'function') throw not_owner()
  await config.apps.acquireLease(config.lease)
}

const dispatch = (request, config, principal, event) => {
  if (request.method === 'POST') return upload(request, config, principal, event)
  if (request.method === 'GET') return list(config, principal)
  if (request.method === 'DELETE') return remove(request, config, principal, event)
  return method_not_allowed()
}

const record_audit = async (config, event, response, started) => {
  event.status = response.status
  event.duration = config.now() - started
  await config.audit(event)
}

const upload = async (request, config, principal, event) => {
  const body = await request.bytes()
  // A parsed request body is a borrow of the tick's arena; deploy is async and
  // control-plane, so take one explicit owned copy before staging.
  const bytes = new Uint8Array(body)
  const bundle = require_entry(await parseBundle(bytes, config.limits))
  await validateImportMap(bundle.files)
  event.host = bundle.host
  event.version = bundle.version
  if (!scopeAllows(principal, bundle.host)) return forbidden()
  const misplaced = await placement_response(request, config, bundle.host, bytes)
  if (misplaced !== null) return misplaced
  const denied = await config.guard.admit(principal, bundle.host, { replay: true })
  if (denied !== null) return denied_response(denied)
  return config.locks.run(bundle.host, () => commit_upload(bundle, config))
}

const commit_upload = async (bundle, config) => {
  const dir = await stage(bundle, config.root)
  await bind_cert(config, bundle.host)
  await config.apps.push({ host: bundle.host, version: bundle.version, dir, entry: bundle.entry })
  return json({ host: bundle.host, version: bundle.version, entry: bundle.entry, files: bundle.files.length }, 201)
}

const require_entry = (bundle) => {
  if (!bundle.files.some((file) => file.path === bundle.entry)) throw new BundleError('entry is not a bundle file')
  return bundle
}

const stage = async (bundle, root) => {
  const dir = posix_join(root, sanitize_host(bundle.host), bundle.version)
  await mkdir(dir)
  for (const file of bundle.files) await write_one(dir, file)
  return dir
}

const write_one = async (dir, file) => {
  const target = posix_join(dir, file.path)
  const parent = target.slice(0, target.lastIndexOf('/'))
  if (parent !== dir) await mkdir(parent)
  await writeFile(target, file.bytes)
}

const list = async (config, principal) => {
  const denied = await config.guard.admit(principal, '*', { replay: false })
  if (denied !== null) return denied_response(denied)
  const apps = await config.apps.list()
  return json({ apps: apps.filter((app) => scopeAllows(principal, app.host)) })
}

const remove = async (request, config, principal, event) => {
  const host = query_host(request)
  if (host === null) return json({ error: 'host is required' }, 400)
  event.host = host
  if (!scopeAllows(principal, host)) return forbidden()
  const misplaced = await placement_response(request, config, host, null)
  if (misplaced !== null) return misplaced
  const denied = await config.guard.admit(principal, host, { replay: true })
  if (denied !== null) return denied_response(denied)
  return config.locks.run(host, () => commit_remove(config, host))
}

const commit_remove = async (config, host) => {
  await config.apps.remove(host)
  await unbind_cert(config, host)
  return new Response(null, { status: 204, headers: NO_STORE })
}

const bind_cert = async (config, host) => {
  if (typeof config.certs?.bind !== 'function') return
  await config.certs.bind(host)
}

const unbind_cert = async (config, host) => {
  if (typeof config.certs?.unbind !== 'function') return
  await config.certs.unbind(host)
}

const placement_response = async (request, config, host, body) => {
  if (config.placement == null) return null
  const checked = config.placement.check(host)
  if (request.headers.get(FORWARD_HEADER) != null) return forwarded_response(config, host, checked, read_tried(request))
  if (checked.local) return null
  return forward_failover(request, config, checked, body, [])
}

const forwarded_response = (config, host, checked, tried) => {
  const owner = config.placement.owner(host, { exclude: tried })
  if (owner === config.placement.self) return null
  return checked.node == null ? not_this_node(checked) : forward_loop(checked)
}

const read_tried = (request) =>
  request.headers.get(FORWARD_HEADER) == null ? [] : parse_tried(request.headers.get(FORWARD_TRIED_HEADER))

const parse_tried = (value) =>
  typeof value === 'string' ? value.split(',').map((id) => id.trim()).filter((id) => id.length > 0) : []

const forward_failover = async (request, config, checked, body, tried) => {
  const tried_ids = unique([...tried, config.placement.self].filter((id) => id != null))
  let last = null
  let attempts = 0
  while (attempts < config.maxForwards) {
    const [target] = config.placement.candidates(checked.host, { exclude: tried_ids })
    if (target == null) break
    attempts += 1
    const response = await send_forward(request, config, target, body, tried_ids).catch(the_error)
    if (!(response instanceof Error) && !FAILOVER_STATUSES.has(response.status)) return relay_response(response)
    if (!(response instanceof Error)) last = response
    tried_ids.push(target.id)
  }
  if (last != null) return relay_response(last)
  if (attempts === 0 && checked.url == null) return not_this_node(checked)
  return forward_failed({ host: checked.host, node: checked.node, tried: tried_ids })
}

const send_forward = (request, config, { url }, body, tried) =>
  config.forward(outgoing_request(request, forwarded_body(request, body), tried), target_url(url, config.path))

const forwarded_body = (request, body) => {
  if (body != null || request.bodyBytes == null) return body
  return new Uint8Array(request.bodyBytes)
}

const outgoing_request = (request, body, tried) => {
  const init = { method: request.method, headers: forwarded_headers(request.headers, tried) }
  if (body != null) init.body = body
  return init
}

const forwarded_headers = (source, tried = []) => {
  const headers = new Headers()
  for (const name of FORWARDED_REQUEST_HEADERS) copy_header(source, headers, name)
  headers.set(FORWARD_HEADER, '1')
  if (tried.length > 0) headers.set(FORWARD_TRIED_HEADER, tried.join(','))
  return headers
}

const copy_header = (source, target, name) => {
  const value = source.get(name)
  if (value != null) target.set(name, value)
}

const target_url = (url, path) => `${String(url).replace(/\/+$/, '')}${path}`

const relay_response = async (response) => {
  const headers = relay_headers(response.headers)
  const body = await response_bytes(response)
  return new Response(body, { status: response.status, statusText: response.statusText, headers })
}

const relay_headers = (source) => {
  const headers = new Headers()
  for (const [name, value] of source) {
    if (HOP_BY_HOP.has(name.toLowerCase())) continue
    headers.append(name, value)
  }
  return headers
}

const response_bytes = (response) => {
  if (response.status === 204 || response.status === 304) return null
  if (typeof response.bytes === 'function') return response.bytes()
  return response.arrayBuffer().then((buffer) => new Uint8Array(buffer))
}

const not_this_node = ({ host, node }) =>
  new Response(JSON.stringify({ error: 'not this node', host, node }), {
    status: 409,
    headers: { ...JSON_HEADERS, 'x-placement-node': String(node) },
  })

const forward_loop = ({ host, node }) =>
  new Response(JSON.stringify({ error: 'forward loop', host, node }), {
    status: 508,
    headers: { ...JSON_HEADERS, 'x-placement-node': String(node) },
  })

const forward_failed = ({ host, node, tried }) => json({ error: 'forward failed', host, node, tried }, 502)

const query_host = (request) => {
  const host = new URL(request.url, 'http://deploy.local').searchParams.get('host')
  return host ? host : null
}

const json = (data, status = 200) => new Response(JSON.stringify(data), { status, headers: JSON_HEADERS })

const unauthorized = () =>
  new Response(JSON.stringify({ error: 'unauthorized' }), {
    status: 401,
    headers: { ...JSON_HEADERS, 'www-authenticate': 'Bearer' },
  })

const forbidden = () => json({ error: 'forbidden' }, 403)

const denied_response = (denied) => (denied.status === 429 ? rate_limited(denied.retryAfter) : unauthorized())

const rate_limited = (retryAfter) =>
  new Response(JSON.stringify({ error: 'rate limited' }), {
    status: 429,
    headers: { ...JSON_HEADERS, 'retry-after': String(retryAfter) },
  })

const method_not_allowed = () => new Response(JSON.stringify({ error: 'method not allowed' }), {
  status: 405,
  headers: { ...JSON_HEADERS, allow: 'GET, POST, DELETE' },
})

const failure_for = (config) => (error) => failure(config, error)

const failure = (config, error) => {
  if (error instanceof BundleError) return json({ error: 'invalid bundle', message: error.message }, 400)
  console.error('rt:deploy:', error?.stack ?? error)
  if (is_not_owner(config, error)) return not_owner_response()
  const status = error?.status === 502 || error?.status === 504 ? error.status : 500
  return json({ error: 'deploy failed' }, status)
}

const is_not_owner = (config, error) =>
  error?.code === 'not_owner' || error?.status === 503 || (config.apps?.fenced === true && config.apps?.leased !== true)

const not_owner_response = () => json({ error: 'not owner' }, 503)

const sanitize_host = (host) => {
  const safe = host.toLowerCase().replace(/[^a-z0-9.*-]/g, '').replaceAll('*', '_wildcard')
  if (safe === '' || safe === '.' || safe === '..') throw new BundleError('invalid host')
  return safe
}

const posix_join = (...parts) => parts.join('/').replace(/\/+/g, '/')
