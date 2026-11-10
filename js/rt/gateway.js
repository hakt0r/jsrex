// rt:gateway — the deploy-node composition shared by the gateway entries.
//
// One call binds the deploy listener (deployServe), HTTP/3 over the same
// `node.handler`, and the plain-HTTP front (ACME webroot + redirect). Static
// `sites`, the headscale `control` site, `/_health`/`/_cloud` and the fallback
// are configuration, not code, so both nodes run this file instead of a copy.

import {
  Headers,
  Request,
  Response,
  createCertStore,
  deployServe,
  effect,
  fileSignal,
  proxy,
  readFile,
  serve,
  staticHandler,
  tunnel,
  writeFile,
} from 'rt:std'
import { createCloudHandler, openStore } from 'rt:cloud'
import { serve as serveQuic } from 'rt:quic'
import { CLOUD_PATH, HEALTH_PATH } from './cloud/schema/constants.js'

const BODYLESS = new Set(['GET', 'HEAD'])
const ACME_PREFIX = '/.well-known/acme-challenge/'
const TOKEN = /^[A-Za-z0-9_-]+$/
const TEXT = { 'content-type': 'text/plain; charset=utf-8' }
const CONTROL_UPGRADE = 'tailscale-control-protocol'
const SECURITY_HEADERS = {
  'strict-transport-security': 'max-age=63072000; includeSubDomains',
  'x-content-type-options': 'nosniff',
  'x-frame-options': 'SAMEORIGIN',
  'referrer-policy': 'strict-origin-when-cross-origin',
  'permissions-policy': 'camera=(), microphone=(), geolocation=(), payment=()',
}

const the_error = (error) => error
const noop = () => {}
const warn = (error) => console.error('gateway:', error.message)
const not_found = () => new Response('Not Found', { status: 404, headers: TEXT })

/**
 * Start a deploy node.
 *
 * `{ host, httpsPort, httpPort?, appsRoot, keys, tls?, acmeRoot?, http?,
 * sites?, cloud?, control?, fallback?, routes?, onDeploy?, afterStart? }`:
 * `tls` is `{ dir, defaultHost?, certPath?, keyPath?, reload?, reloadSignal? }`,
 * `http` is `{ host?, h2c?, redirect? }`, `cloud` is `{ host?, store?, handler? }`,
 * `gc` is `{ interval?, keep? }` for periodic bundle pruning with an optional
 * `onGc` report handler, and `fallback` is `'not-found'` or
 * `{ host, keepOriginalHost? }`.
 */
export async function startGateway(options) {
  const state = { node: null, h3: null }
  const tls = await openTls(options)
  const cloud = await openCloud(options, state)
  const node = await deployServe(deployOptions(options, state, tls, cloud))
  state.node = node
  state.h3 = startQuic(options, state, tls)
  const http = startHttp(options)
  const refreshIdentities = () => refresh(state, tls)
  await watchIdentities(options, refreshIdentities)
  await options.afterStart?.({ node, h3: state.h3, http, certs: tls?.store, refreshIdentities })
  log(options, node, state.h3, tls)
  return { node, h3: state.h3, http, certs: tls?.store, refreshIdentities }
}

const openTls = async (options) => {
  const spec = options.tls
  if (spec == null) return null
  const store = createCertStore({ dir: spec.dir, strict: false, onError: warn })
  await store.sync().catch(warn)
  const paths = tlsPaths(store, spec)
  if (paths === null) throw new Error('gateway: tls has no identity')
  return {
    store,
    specs: store.list().map((host) => ({ names: [host], ...certPaths(spec.dir, host) })),
    identities: store.identities(),
    inline: await readIdentity(paths),
    paths,
    attach: spec.reloadSignal != null || spec.attach === true,
    reload: spec.reload !== false,
  }
}

const tlsPaths = (store, spec) => {
  if (spec.certPath != null) return { certPath: spec.certPath, keyPath: spec.keyPath }
  const host = spec.defaultHost ?? store.list()[0]
  return host == null ? null : certPaths(spec.dir, host)
}

const certPaths = (dir, host) => {
  const stem = host.replaceAll('*', '_wildcard')
  return { certPath: `${dir}/${stem}.pem`, keyPath: `${dir}/${stem}.key` }
}

const readIdentity = async (paths) => ({
  cert: await readFile(paths.certPath, { encoding: 'utf8' }),
  key: await readFile(paths.keyPath, { encoding: 'utf8' }),
})

const openCloud = async (options, state) => {
  const spec = options.cloud
  if (spec == null) return null
  const store = spec.store ?? (await openStore())
  const context = { store, keys: options.keys ?? [], apps: () => state.node?.apps }
  const handler = spec.handler == null ? createCloudHandler(context) : await spec.handler(context)
  return { handler, host: spec.host ?? null }
}

const deployOptions = (options, state, tls, cloud) => ({
  root: options.appsRoot,
  name: options.name,
  cell: options.cell,
  keys: options.keys,
  host: options.host ?? '::',
  port: options.httpsPort,
  tls: tlsOptions(tls),
  certs: tls?.attach === true ? tls.store : undefined,
  routes: buildRoutes(options, cloud),
  fallback: buildFallback(options, state),
  onDeploy: options.onDeploy,
  gc: options.gc,
  maxBytes: options.maxBytes,
  maxFiles: options.maxFiles,
  onGc: options.onGc,
  diagnostics: options.diagnostics,
  metrics: options.metrics,
  inspect: options.inspect,
  onProbe: options.onProbe,
  started: options.started,
})

const tlsOptions = (tls) => {
  if (tls == null) return undefined
  if (tls.attach) return { identities: [], default: tls.paths, reload: tls.reload }
  return { identities: tls.specs, default: tls.paths, reload: tls.reload }
}

const buildRoutes = (options, cloud) => (routes) => {
  if (cloud !== null) {
    routes.get(HEALTH_PATH, scoped(cloud.host, () => Response.json({ ok: true })))
    routes.mount(CLOUD_PATH, scoped(cloud.host, cloud.handler))
  }
  return options.routes?.(routes) ?? routes
}

const scoped = (host, handler) => (request) =>
  host == null || hostOf(request) === host ? handler(request) : not_found()

const buildFallback = (options, state) => {
  const sites = siteTable(options.sites)
  const control = options.control == null ? null : controlSite(options.control)
  const fallback = fallbackHandler(options.fallback, state)
  return (request) => {
    const host = hostOf(request)
    if (control !== null && host === options.control.host) return control(request)
    const site = sites[host]
    if (site !== undefined) return site(request)
    return fallback(request)
  }
}

const fallbackHandler = (spec, state) => {
  if (spec == null || spec === 'not-found') return not_found
  return forwardFallback(spec, state)
}

const forwardFallback = (spec, state) => async (request) => {
  const apps = state.node?.apps
  if (apps == null) return new Response('bad gateway\n', { status: 502, headers: TEXT })
  return apps.handler(await forwardRequest(spec, request))
}

const forwardRequest = async (spec, request) => {
  const url = new URL(request.url, `https://${spec.host}`)
  const target = `https://${spec.host}${url.pathname}${url.search}`
  const body = BODYLESS.has(request.method) ? undefined : await request.bytes()
  return new Request(target, { method: request.method, headers: forwardHeaders(spec, request, url), body })
}

const forwardHeaders = (spec, request, url) => {
  const headers = new Headers(request.headers)
  if (spec.keepOriginalHost === true) headers.set('x-forwarded-host', request.headers.get('host') ?? url.host)
  headers.set('host', spec.host)
  return headers
}

const siteTable = (sites) =>
  Object.fromEntries(Object.entries(sites ?? {}).map(([host, dir]) => [host, staticSite(dir)]))

const staticSite = (dir) => {
  const handler = staticHandler(dir)
  return async (request) => decorate(await handler(request))
}

const decorate = (response) => {
  for (const [name, value] of Object.entries(SECURITY_HEADERS)) response.headers.set(name, value)
  return response
}

const controlSite = (spec) => {
  const forward = proxy(spec.proxy)
  const root = staticSite(spec.rootDir)
  const web = staticSite(spec.webRoot)
  return async (request) => {
    if (isControlUpgrade(request)) return tunnel(request, spec.upstream)
    const path = pathOf(request)
    if (request.method === 'GET' && path === '/') return root(request)
    if (path === '/web' || path.startsWith('/web/')) return web(subPath(request, path))
    return forward(request)
  }
}

const subPath = (request, path) => {
  const rest = path.slice('/web'.length) || '/'
  const query = new URL(request.url, 'http://jsrex.local').search
  return new Request(`${rest}${query}`, { method: request.method })
}

const isControlUpgrade = (request) =>
  request.method === 'POST' && (request.headers.get('upgrade') ?? '').toLowerCase() === CONTROL_UPGRADE

const startQuic = (options, state, tls) => {
  if (tls == null) return null
  return serveQuic(
    {
      host: options.host ?? '::',
      port: options.httpsPort,
      cert: tls.inline.cert,
      key: tls.inline.key,
      identities: tls.identities,
    },
    quicAnswer(state),
  )
}

// HTTP/3 carries the host as `:authority` (exposed as `host`) and no HTTP/1
// head, so the stream is rebuilt as a web `Request` before the router sees it.
const quicAnswer = (state) => async (raw) => {
  const response = await state.node.handler(asRequest(raw))
  return { status: response.status, headers: [...response.headers], body: await responseBody(response) }
}

const asRequest = (raw) =>
  new Request(`https://${raw.headers.get('host') ?? 'localhost'}${raw.url}`, {
    method: raw.method,
    headers: raw.headers,
    body: BODYLESS.has(raw.method) ? undefined : raw.body,
  })

const responseBody = async (response) => {
  if (response.isStream) return response.bytes()
  const bytes = response.bodyBytes
  if (bytes != null) return bytes
  return response.bytes()
}

const startHttp = (options) => {
  if (options.httpPort == null) return null
  const http = options.http ?? {}
  return serve(
    { host: http.host ?? options.host ?? '::', port: options.httpPort, h2c: http.h2c === true },
    httpFront(options),
  )
}

const httpFront = (options) => async (request) => {
  const challenge = await acmeResponse(options.acmeRoot, request)
  if (challenge !== null) return challenge
  const control = options.control
  if (control != null && hostOf(request) === control.host && isControlUpgrade(request)) {
    return tunnel(request, control.upstream)
  }
  return redirectToTls(options.http?.redirect ?? 308, request)
}

const acmeResponse = async (root, request) => {
  const name = root == null ? null : challengeName(request)
  if (name === null) return null
  const body = await readFile(`${root}${ACME_PREFIX}${name}`).catch(the_error)
  if (body instanceof Error) return new Response('not found\n', { status: 404, headers: TEXT })
  return new Response(body, { status: 200, headers: TEXT })
}

const challengeName = (request) => {
  const path = pathOf(request)
  if (!path.startsWith(ACME_PREFIX)) return null
  const name = path.slice(ACME_PREFIX.length)
  return TOKEN.test(name) ? name : null
}

const redirectToTls = (status, request) => {
  const url = new URL(request.url, 'http://jsrex.local')
  return Response.redirect(`https://${hostOf(request)}${url.pathname}${url.search}`, status)
}

const refresh = async (state, tls) => {
  if (tls == null) return null
  const result = await tls.store.sync().catch(the_error)
  if (result instanceof Error) {
    warn(result)
    return result
  }
  if (state.h3 !== null) state.h3.setIdentities(tls.store.identities())
  return result
}

const watchIdentities = async (options, refreshIdentities) => {
  const path = options.tls?.reloadSignal
  if (path == null) return
  await writeFile(path, '').catch(noop)
  const changed = fileSignal(path)
  let ready = false
  effect(() => {
    changed.value
    if (ready) refreshIdentities().catch(warn)
  })
  await refreshIdentities()
  ready = true
}

const log = (options, node, h3, tls) => {
  const certs = tls == null ? 0 : tls.identities.length
  const where = `${options.host ?? '::'}:${options.httpsPort}`
  const apps = node.apps.list().length
  console.log(`jsrex gateway: tls ${where}, quic ${h3?.port ?? 'off'} (${apps} apps, ${certs} certs)`)
  if (options.httpPort == null) return
  const httpHost = options.http?.host ?? options.host ?? '::'
  console.log(`jsrex gateway: http ${httpHost}:${options.httpPort}`)
}

const hostOf = (request) =>
  (request.headers.get('host') ?? '').split(':')[0].toLowerCase().replace(/\.$/, '')

const pathOf = (request) => new URL(request.url, 'http://jsrex.local').pathname
