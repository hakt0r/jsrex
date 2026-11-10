import { buckets_of, is_active } from './schema/accessors.js'
import { SCOPES } from './schema/constants.js'
import { apps_catalog_of, catalog_of, materialise, find_record } from './schema.js'
import { plan_certs, plan_dns, plan_gateway } from './derive/index.js'

const WEB = '@web'

const tags_of = (record) => (Array.isArray(record?.spec?.tags) ? record.spec.tags : [])
const nodes_of = (records) => records.filter((record) => record?.kind === 'node')

export const node_of = (records, name) => {
  const nodes = nodes_of(records)
  if (typeof name === 'string' && name !== '') return nodes.find((node) => node.name === name) ?? null
  return ranked(nodes)[0]?.node ?? null
}

const ranked = (nodes) => nodes.map((node) => ({ node, score: score_of(node) })).sort(by_score)

const score_of = (node) => tags_of(node).filter((tag) => SCOPES.includes(tag) || tag === WEB).length
const by_score = (left, right) => right.score - left.score || by_name(left.node, right.node)
const by_name = (left, right) => (left.name < right.name ? -1 : left.name > right.name ? 1 : 0)

export const plan_cloud = (records, options = {}) => {
  const node = node_of(records, options.node)
  const hosts = node === null ? [] : materialise(records, node)
  const dns = plan_dns(records, hosts)
  const certs = plan_certs(records)
  return {
    node: node?.name ?? null,
    routes: hosts,
    hosts,
    buckets: plan_buckets(records),
    dns,
    certs,
    gateway: plan_gateway(records),
    gate: plan_gate(records, hosts),
    errors: errors_of(dns, certs),
  }
}

const errors_of = (dns, certs) => [
  ...dns.errors,
  ...(certs instanceof Error ? [{ path: 'cert', message: certs.message }] : []),
]

export const plan_gate = (records, hosts) => ({
  catalog: catalog_of(records),
  apps: apps_catalog_of(records),
  buckets: plan_buckets(records),
  access: hosts.map((route) => access_row(records, route)).sort(by_host),
})

export const plan_buckets = (records) => buckets_of(records).filter(is_active).map(bucket_row).sort(by_bucket)

const bucket_row = (bucket) => {
  const spec = bucket.spec ?? {}
  const source = typeof spec.source === 'string' && spec.source !== '' ? spec.source : spec.host
  const hosts = Array.isArray(spec.hosts) ? [...new Set(spec.hosts)] : [...new Set([spec.host, source])]
  const access = spec.access ?? {}
  return {
    bucket: bucket.name,
    host: spec.host,
    source,
    root: typeof spec.root === 'string' ? spec.root : null,
    hosts,
    public: access.public === true,
    list: spec.list !== false,
    immutable: spec.immutable !== false,
    maxBytes: count(spec.maxBytes),
    maxObjects: count(spec.maxObjects),
    ttl: count(spec.ttl),
    cache: {
      maxBytes: count(spec.cache?.maxBytes),
      maxObjects: count(spec.cache?.maxObjects),
      ttl: count(spec.cache?.ttl),
    },
    require: require_of(access),
  }
}

const count = (value) => (Number.isInteger(value) && value >= 0 ? value : 0)
const by_bucket = (left, right) => (left.bucket < right.bucket ? -1 : left.bucket > right.bucket ? 1 : 0)

const access_row = (records, { host, app, scope }) => {
  const spec = find_record(records, 'app', app)?.spec ?? {}
  const access = spec.access ?? {}
  return {
    host,
    app,
    label: typeof spec.label === 'string' && spec.label !== '' ? spec.label : app,
    scope,
    admin: spec.admin === true,
    surface: spec.surface === 'session' || spec.surface === 'mixed' ? spec.surface : 'public',
    public: access.public === true,
    require: require_of(access),
  }
}

const require_of = (access) => ({
  any: list_of(access?.require?.any),
  all: list_of(access?.require?.all),
})

const list_of = (value) => (Array.isArray(value) ? [...value] : [])

const by_host = (left, right) => (left.host < right.host ? -1 : left.host > right.host ? 1 : 0)
