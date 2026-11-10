import { normalize_host } from '../apps/record.js'

const FNV_OFFSET = 0x811c9dc5
const FNV_PRIME = 0x01000193
const LOCAL = 'local'
const HASH = 'hash'

const node_id = (node) => {
  if (typeof node === 'string') return node
  return String(node?.id ?? node?.name ?? node)
}

const node_url = (node) => {
  if (node == null || typeof node !== 'object') return null
  return typeof node.url === 'string' && node.url.length > 0 ? node.url : null
}

const node_record = (node) => ({ id: node_id(node), url: node_url(node) })

const normalize_nodes = (nodes) =>
  (Array.isArray(nodes) ? nodes : []).map(node_record).filter((node) => node.id.length > 0)

const hash_host = (host) => {
  let value = FNV_OFFSET
  for (let index = 0; index < host.length; index += 1) {
    value ^= host.charCodeAt(index)
    value = Math.imul(value, FNV_PRIME) >>> 0
  }
  return value >>> 0
}

const choose = (nodes, host) => nodes[hash_host(normalize_host(host)) % nodes.length]

const as_list = (value) => {
  if (value == null) return []
  return Array.isArray(value) ? value : [value]
}

const as_set = (value) => new Set(as_list(value).map(String))

const rotate = (ids, primary) => {
  const at = ids.indexOf(primary)
  if (at < 0) return ids
  return ids.slice(at).concat(ids.slice(0, at))
}

const health_check = (options) => {
  if (typeof options.healthy === 'function') return options.healthy
  if (typeof options.health === 'function') return options.health
  if (typeof options.health?.isHealthy === 'function') return (id) => options.health.isHealthy(id)
  return null
}

const fallback_order = (options) => (Array.isArray(options.fallback) ? options.fallback.map(node_id) : [])

const unique = (values) => [...new Set(values)]

export function createPlacement(options = {}) {
  const records = normalize_nodes(options.nodes)
  const ids = records.map((node) => node.id)
  const urls = new Map(records.map((node) => [node.id, node.url]))
  const self = options.self == null ? ids[0] ?? null : node_id(options.self)
  const strategy = options.strategy === LOCAL ? LOCAL : HASH
  const healthy = health_check(options)
  const fallbacks = fallback_order(options)
  const fallback_enabled = options.fallback !== false

  const resolve = (host) => {
    if (ids.length === 0) return self
    if (strategy === LOCAL) return self ?? ids[0]
    return choose(ids, host)
  }

  const url = (host) => urls.get(resolve(host)) ?? null

  const check = (host) => {
    const node = resolve(host)
    return { host: normalize_host(host), node, url: urls.get(node) ?? null, local: node === self }
  }

  const is_healthy = (id) => healthy == null || healthy(id) === true

  const sequence = (host) => {
    const primary = resolve(host)
    if (!fallback_enabled) return unique([primary].filter((id) => urls.has(id)))
    const ring = rotate(ids, primary)
    return unique([primary, ...fallbacks, ...ring].filter((id) => urls.has(id)))
  }

  const is_excluded = (id, excluded) => excluded.has(id) || excluded.has(String(urls.get(id)))

  const owner = (host, { exclude } = {}) => {
    const excluded = as_set(exclude)
    return sequence(host).find((id) => !is_excluded(id, excluded) && is_healthy(id)) ?? null
  }

  const candidates = (host, { exclude } = {}) => {
    const excluded = as_set(exclude)
    return sequence(host)
      .filter((id) => id !== self)
      .filter((id) => !is_excluded(id, excluded) && is_healthy(id))
      .filter((id) => urls.get(id) != null)
      .map((id) => ({ id, url: urls.get(id) }))
  }

  return { nodes: ids, self, strategy, resolve, url, check, owner, candidates }
}
