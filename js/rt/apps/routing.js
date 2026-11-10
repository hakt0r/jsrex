import { is_expired } from './objects.js'
import { normalize_host } from './record.js'

const LOCAL = 'http://jsrex.local'
const WILDCARD = '*.'
const ALL = '*'

const is_wildcard = (pattern) => pattern.startsWith(WILDCARD)

const matches = (pattern, host) =>
  pattern === host || pattern === ALL || (is_wildcard(pattern) && host.endsWith(pattern.slice(1)))

const request_path = (request) => new URL(request.url, LOCAL).pathname

const request_method = (request) => String(request.method ?? 'GET').toUpperCase()

const methods_for = (method) => (method === 'HEAD' ? ['HEAD', 'GET'] : [method])

const host_patterns = (state) => [
  ...state.routes.keys(),
  ...[...state.objects.records.values()].map((record) => record.host),
]

const host_tiers = (state, host) => {
  const patterns = host_patterns(state).filter((pattern) => is_wildcard(pattern) && matches(pattern, host))
  const wildcards = [...new Set(patterns)]
  wildcards.sort((left, right) => right.length - left.length || left.localeCompare(right))
  return [host, ...wildcards, ALL]
}

const newest_object = (records, tier, path, methods) => {
  let newest = null
  for (const record of records.values()) {
    if (record.host !== tier || record.path !== path) continue
    if (!methods.includes(record.method) || is_expired(record)) continue
    if (newest === null || record.created > newest.created) newest = record
  }
  return newest
}

export const resolve_route = (state, request) => {
  const host = normalize_host(request.headers.get('host'))
  const path = request_path(request)
  const methods = methods_for(request_method(request))
  for (const tier of host_tiers(state, host)) {
    const record = newest_object(state.objects.records, tier, path, methods)
    if (record !== null) return { kind: 'object', record }
    const entry = state.routes.get(tier)
    if (entry !== undefined) return { kind: 'bundle', entry }
  }
  return null
}
