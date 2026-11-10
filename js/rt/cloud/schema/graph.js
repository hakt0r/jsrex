import { apps_of, buckets_of, certs_of, grants_of, hosts_map, is_active, records_of, zones_of } from './accessors.js'
import { derived_candidates } from './derive.js'
import { validate_record } from './envelope.js'
import { is_object, is_text, issue } from './predicates.js'
import { record_key } from './records.js'

export const validate_graph = (records) => {
  if (!Array.isArray(records)) return { ok: false, errors: [{ record: '?', path: '', message: 'records must be an array' }] }
  const errors = [
    ...records.flatMap(record_errors),
    ...check_keys_unique(records),
    ...check_hosts_unique(records),
    ...check_grants_unique(records),
    ...check_buckets(records),
    ...check_app_certs(records),
    ...check_require_declared(records),
    ...check_certs(records),
    ...check_shadows(records),
  ]
  return errors.length === 0 ? { ok: true, records } : { ok: false, errors }
}

const record_errors = (record) => {
  const result = validate_record(record)
  return result.ok ? [] : result.errors
}

const check_keys_unique = (records) => {
  const seen = new Set()
  return records.flatMap((record) => {
    const key = record_key(record)
    if (seen.has(key)) return [issue(record, 'name', `duplicate record ${key}`)]
    seen.add(key)
    return []
  })
}

const check_hosts_unique = (records) => {
  const seen = new Map()
  const errors = []
  for (const app of apps_of(records)) {
    for (const [scope, hosts] of Object.entries(hosts_map(app))) {
      if (!Array.isArray(hosts)) continue
      for (const host of hosts) {
        const prior = seen.get(host)
        if (prior === undefined) seen.set(host, app.name)
        else if (prior !== app.name) errors.push(issue(app, `spec.hosts.${scope}`, `host ${host} is already declared by app:${prior}`))
      }
    }
  }
  return errors
}

const check_grants_unique = (records) => {
  const owners = new Map()
  return grants_of(records).flatMap(({ app, grant }) => {
    if (!is_text(grant.tag)) return []
    const prior = owners.get(grant.tag)
    owners.set(grant.tag, prior ?? app.name)
    return prior && prior !== app.name ? [issue(app, 'spec.access.grants', `grant ${grant.tag} is already declared by app:${prior}`)] : []
  })
}

const check_buckets = (records) => {
  const owners = new Map()
  for (const app of apps_of(records).filter(is_active)) {
    for (const hosts of Object.values(hosts_map(app))) {
      if (Array.isArray(hosts)) for (const host of hosts) owners.set(host, app.name)
    }
  }
  return buckets_of(records).flatMap((bucket) => bucket_errors(bucket, owners))
}

const bucket_hosts = (bucket) => {
  const spec = bucket.spec ?? {}
  if (Array.isArray(spec.hosts)) return spec.hosts
  return [spec.host, spec.source].filter(is_text)
}

const bucket_errors = (bucket, owners) => {
  const hosts = bucket_hosts(bucket)
  const missing = hosts.flatMap((host, i) => (owners.has(host) ? [] : [issue(bucket, `spec.hosts[${i}]`, `${host} is not declared by an enabled app`)]))
  const apps = new Set(hosts.map((host) => owners.get(host)).filter(Boolean))
  const mixed = apps.size > 1 ? [issue(bucket, 'spec.hosts', 'bucket hosts must belong to one app')] : []
  return [...missing, ...mixed]
}

const check_app_certs = (records) => {
  const names = new Set(certs_of(records).map((cert) => cert.name))
  return apps_of(records).flatMap((app) => {
    const ref = app.spec?.cert
    if (!is_text(ref) || ref === 'auto' || ref === 'none' || names.has(ref)) return []
    return [issue(app, 'spec.cert', `${ref} is not a cert record`)]
  })
}

const check_require_declared = (records) => {
  const declared = new Set(grants_of(records).map(({ grant }) => grant.tag).filter(is_text))
  return [...apps_of(records), ...buckets_of(records)].flatMap((record) => require_errors(record, declared))
}

const require_errors = (app, declared) => {
  const require = app.spec?.access?.require ?? {}
  return ['any', 'all'].flatMap((key) => {
    const tags = require[key]
    if (!Array.isArray(tags)) return []
    return tags.flatMap((tag, i) => (declared.has(tag) ? [] : [issue(app, `spec.access.require.${key}[${i}]`, `grant ${tag} is not declared by any app`)]))
  })
}

const check_certs = (records) => {
  const cloud = new Set(zones_of(records).filter((zone) => zone.spec?.managed === 'cloud').map((zone) => zone.name))
  const known = new Set(zones_of(records).map((zone) => zone.name))
  return certs_of(records).flatMap((cert) => cert_errors(cert, cloud, known))
}

const cert_errors = (cert, cloud, known) => {
  const auto = cert.spec?.auto
  const missing = Array.isArray(auto) ? auto.flatMap((name, i) => (cloud.has(name) ? [] : [issue(cert, `spec.auto[${i}]`, `${name} is not a managed zone`)])) : []
  if (cert.spec?.challenge !== 'dns') return missing
  const domains = cert.spec?.domains
  const uncovered = Array.isArray(domains) ? domains.flatMap((domain, i) => (covered_by(domain, known) ? [] : [issue(cert, `spec.domains[${i}]`, `${domain} has no zone record`)])) : []
  return [...missing, ...uncovered]
}

const covered_by = (domain, zones) => {
  const name = domain.startsWith('*.') ? domain.slice(2) : domain
  return [...zones].some((zone) => name === zone || name.endsWith(`.${zone}`))
}

const check_shadows = (records) => {
  const apps = apps_of(records)
  return zones_of(records)
    .filter((zone) => zone.spec?.managed !== 'legacy')
    .flatMap((zone) => shadow_errors(zone, apps, zone_node(zone, records)))
}

const zone_node = (zone, records) => {
  const nodes = records_of(records, 'node')
  const tag = zone.spec?.wildcard
  return nodes.find((node) => tag && node_has_tag(node, tag)) ?? nodes.find((node) => node_has_tag(node, '@web')) ?? null
}

const shadow_errors = (zone, apps, node) => {
  const candidates = new Set(derived_candidates(zone, apps, node).map(candidate_key))
  const records = zone.spec?.records
  if (!Array.isArray(records)) return []
  return records.flatMap((entry, i) => {
    if (!is_object(entry) || entry.shadow === true) return []
    return candidates.has(candidate_key(entry)) ? [issue(zone, `spec.records[${i}].shadow`, 'explicit record collides with a derived record; set shadow: true')] : []
  })
}

const candidate_key = (entry) => `${normalise_owner(entry?.owner)}|${entry?.type}`
const normalise_owner = (owner) => (typeof owner === 'string' ? owner.toLowerCase().replace(/\.$/, '') : '')
const node_has_tag = (node, tag) => Array.isArray(node?.spec?.tags) && node.spec.tags.includes(tag)
