import { openApps } from '../apps.js'
import { serve } from '../http.js'
import { router } from '../net/router.js'
import { deploy } from './handler.js'
import { diagnostics as create_diagnostics } from './diagnostics.js'
import { probe as create_probe } from './probe.js'
import { live_inspector } from '../probe/inspect.js'
import { DEPLOY_PATH } from '../cloud/schema/constants.js'

const PROBE_KIND = 'x-jsrex-kind'
const PROBE = 'probe'
const SERVE_KEYS = ['host', 'port', 'backlog', 'tls', 'reusePort', 'threads', 'h2c', 'adoptTls', 'unix']

const the_error = (error) => error
const noop = () => {}

const serve_options = (options) =>
  Object.fromEntries(SERVE_KEYS.filter((key) => options[key] !== undefined).map((key) => [key, options[key]]))

const deploy_options = (options, apps) => ({
  root: options.root,
  apps,
  keys: options.keys,
  token: options.token,
  validate: options.validate,
  issuer: options.issuer,
  audience: options.audience,
  leeway: options.leeway,
  maxTtl: options.maxTtl,
  maxBytes: options.maxBytes,
  maxFiles: options.maxFiles,
  guard: options.guard,
  locks: options.locks,
  lockBackend: options.lockBackend,
  lease: options.lease,
  placement: options.placement,
  certs: options.certs,
  replay: options.replay,
  replayTtl: options.replayTtl,
  revoked: options.revoked,
  rateLimit: options.rateLimit,
  onDeploy: options.onDeploy,
  now: options.now,
})

const mount_probe = (routes, apps, options) => {
  const created = create_probe({ apps, ...options })
  created.mount(routes)
  return created
}

const close = (server, apps, sweeper, diag) => async () => {
  if (sweeper !== null) clearInterval(sweeper)
  diag?.close()
  server.close()
  await apps.close()
}

const is_probe = (request) => String(request.headers.get(PROBE_KIND) ?? '').toLowerCase() === PROBE

const apps_fallback = (apps, fallback) => {
  if (typeof fallback !== 'function') return apps.handler
  return async (request) => {
    const response = await apps.handler(request)
    if (response.status !== 404) return response
    return host_known(apps, request) ? response : fallback(request)
  }
}

const host_known = (apps, request) => {
  const host = request_host(request)
  return apps.list().some((app) => matches_host(app.host, host))
}

const request_host = (request) =>
  (request.headers.get('host') ?? '').split(':')[0].toLowerCase().replace(/\.$/, '')

const matches_host = (pattern, host) =>
  pattern === host || (pattern.startsWith('*.') && host.endsWith(pattern.slice(1)))

const attach_certs = async (certs, server) => {
  if (typeof certs?.attach !== 'function') return
  await certs.attach(server)
}

const start_gc = (apps, options) => {
  const interval = Number(options.gc?.interval)
  if (!Number.isFinite(interval) || interval <= 0) return null
  const timer = setInterval(() => gc_tick(apps, options), Math.max(1_000, Math.floor(interval)))
  timer?.unref?.()
  return timer
}

const gc_tick = (apps, options) => {
  const report = apps.gc(options.gc)
  if (typeof options.onGc !== 'function') return report.catch(noop)
  return report.then((value) => options.onGc(value)).catch(noop)
}

const open = async (options) => {
  const apps =
    options.apps ??
    (await openApps({
      root: options.root,
      cell: options.cell,
      memory: options.memory === true,
      name: options.name,
      lease: options.lease,
      gc: options.gc,
      onGc: options.onGc,
      onLeaseLost: options.onLeaseLost,
      orphanTtl: options.orphanTtl,
    }))
  if (options.load !== false) await apps.load()
  return apps
}

/**
 * Serve a deploy target: bind a listener, restore the routes already in the
 * durable app table, and accept new bundles at `path`.
 *
 * The configuration names no hosts and no apps. Apps arrive as pushes and
 * survive a restart through the app table's cell; `serve` options (`port`,
 * `tls`, `h2c`, …) configure the listener exactly as they do for `serve()`.
 *
 * `routes(router)` may add health checks, proxies or other routes; they run
 * before the control endpoint and the app fallback. Pass `apps` to compose with
 * an app table you opened yourself, `fallback` to replace the app table's 404,
 * or `load: false` to skip restoring persisted routes.
 */
export async function deployServe(options = {}) {
  const apps = await open(options)
  const control = deploy(deploy_options(options, apps))
  const base = router()
  const routes = options.routes?.(base) ?? base
  let server = null
  const diag = options.diagnostics === false
    ? null
    : create_diagnostics({
        ...deploy_options(options, apps),
        apps,
        routes,
        server: () => server,
        started: options.started ?? Date.now(),
        metrics: options.metrics ?? null,
        inspect: options.inspect ?? live_inspector,
        onProbe: options.onProbe,
      })
  const control_dispatch = (request) =>
    diag === null || !is_probe(request) ? control(request) : diag(request)
  routes.mount(options.path ?? DEPLOY_PATH, control_dispatch)
  const handler = routes.fallback(apps_fallback(apps, options.fallback))
  server = serve(serve_options(options), handler.handler)
  const attached = await attach_certs(options.certs, server).catch(the_error)
  if (attached instanceof Error) {
    server.close()
    await apps.close()
    throw attached
  }
  const sweeper = options.apps == null ? null : start_gc(apps, options)
  return {
    server,
    apps,
    handler: handler.handler,
    deploy: control_dispatch,
    diagnostics: diag,
    probe: (probe_options) => mount_probe(routes, apps, probe_options),
    close: close(server, apps, sweeper, diag),
  }
}
