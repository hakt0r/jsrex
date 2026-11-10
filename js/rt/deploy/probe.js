import { incision, json } from '../probe/envelope.js'

const DEFAULT_TTL = 30_000

const summarize = (apps) => {
  const entries = typeof apps?.list === 'function' ? apps.list() : []
  return entries.map(({ host, version }) => ({ host, version }))
}

const report_of = (apps, inspect) => (typeof inspect === 'function' ? inspect() : { apps: summarize(apps) })

/**
 * A deploy probe: one temporary, randomly named route that reports a snapshot of
 * the node and disappears on the first read or when its TTL elapses.
 */
export function probe(options = {}) {
  const { apps, inspect, ttl = DEFAULT_TTL, once = true, now = Date.now, random, path } = options
  const inspect_now = () => report_of(apps, inspect)
  const route = (request, ctx, meta) =>
    json({ probe: meta.path, created: meta.created, expires: meta.expires, ...inspect_now() })
  const created = incision({ ttl, once, now, random, path, route })
  return {
    path: created.path,
    expires: created.expires,
    handler: created.handler,
    mount: created.mount,
    close: created.close,
    inspect: inspect_now,
    gone: created.gone,
  }
}
