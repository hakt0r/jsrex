import { incision, json } from './envelope.js'

const server_ok = (server) => server?.bound !== false && server?.listening !== false
const apps_ok = (apps) =>
  typeof apps?.list !== 'function' ? true : apps.list().every((app) => app.ready !== false)
const lease_ok = (lease) => lease?.held !== false

const default_checks = ({ server, apps, lease }) => [
  { name: 'server', ok: server_ok(server) },
  { name: 'apps', ok: apps_ok(apps) },
  { name: 'lease', ok: lease_ok(lease) },
]

const verdict_of = (checks) => {
  const failed = checks.filter(({ ok }) => ok !== true).map(({ name }) => name)
  return { ok: failed.length === 0, status: failed.length === 0 ? 'ok' : 'degraded', failed, checks }
}

/**
 * One readiness verdict from the live node, then the route disappears. There is
 * no standing health endpoint; an operator asks once or mounts their own.
 */
export function health(options = {}) {
  const { checks = null } = options
  const evaluate = () => verdict_of(Array.isArray(checks) ? checks : default_checks(options))
  const route = (request, ctx, meta) => {
    const verdict = evaluate()
    return json({ probe: meta.path, created: meta.created, expires: meta.expires, ...verdict }, verdict.ok ? 200 : 503)
  }
  return incision({ ...options, prefix: '/_health', route })
}
