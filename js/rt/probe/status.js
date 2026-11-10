import { incision, json } from './envelope.js'

const value_of = (cell) => {
  const value = cell?.value ?? cell
  return Number.isFinite(Number(value)) ? Number(value) : 0
}
const app_of = ({ host, version, entry }) => ({ host, version, entry })
const listed = (apps) => (typeof apps?.list === 'function' ? apps.list() : [])

/**
 * One snapshot of the live node: the app table, the tick/ring/cell counters and
 * the process uptime. It reads the cells the runtime is already maintaining; it
 * does not start a second runtime.
 */
export function status(options = {}) {
  const { apps, metrics = null, started = Date.now(), now = Date.now } = options
  const snapshot = (meta) => ({
    probe: meta.path,
    created: meta.created,
    expires: meta.expires,
    at: now(),
    uptime: Math.max(0, now() - started),
    apps: listed(apps).map(app_of),
    ...(metrics === null
      ? {}
      : {
          ticks: value_of(metrics.tickCount),
          connections: value_of(metrics.connectionCount),
          inFlightOps: value_of(metrics.inFlightOps),
          cells: value_of(metrics.cellCount),
        }),
  })
  return incision({ ...options, prefix: '/_status', route: (request, ctx, meta) => json(snapshot(meta)) })
}
