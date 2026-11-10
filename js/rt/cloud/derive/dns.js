import { SCOPE_ORDER } from '../schema/constants.js'
import { parse } from './parse.js'
import { emit } from './format.js'

const DEFAULT_TTL = { record: 43200, txt: 600, ns: 43200, wildcard: 43200, acme: 300 }
const ACME_PREFIX = '_acme-challenge.'
const WEB_TAG = '@web'
const NO_PLAN = { entries: [], errors: [] }

export const plan_dns = (records, hosts = []) => {
  const graph = Array.isArray(records) ? records : []
  const zones = graph.filter((record) => record.kind === 'zone')
  const errors = []
  const plans = zones
    .map((zone) => {
      const planned = plan_zone(graph, hosts, zone)
      errors.push(...planned.errors)
      return { apex: zone.name, entries: order_entries(planned.entries) }
    })
    .sort(by_apex)
  const text = emit({ headTtl: head_ttl(zones), zones: plans.map(as_zone) })
  const lines = plans.flatMap((plan) => plan.entries.map(line_entry))
  return { text, lines, errors }
}

export const compile_dns = (records, hosts = []) => plan_dns(records, hosts).text

export const preserve_ephemeral = (compiled_text, live_text) => {
  const compiled = parse(compiled_text)
  const live = parse(live_text)
  const present = new Set(records_of(compiled.zones).map(render))
  const ephemeral = records_of(live.zones).filter((record) => is_ephemeral(record) && !present.has(render(record)))
  const zones = with_ephemeral(compiled.zones, live.zones, ephemeral)
  return { text: emit({ headTtl: compiled.headTtl, zones }), preserved: ephemeral.length }
}

const plan_zone = (records, hosts, zone) => {
  const derived = zone_derived(records, hosts, zone)
  const explicit = zone_explicit(zone)
  const merged = merge_entries(zone.name, derived.entries, explicit)
  return { entries: merged.entries, errors: unique_errors([...derived.errors, ...merged.errors]) }
}

const zone_derived = (records, hosts, zone) => {
  const apex = zone.name
  const spec = zone.spec ?? {}
  const defaults = zone_defaults(spec)
  const web = first_node(records, WEB_TAG)
  const wildcard = spec.wildcard ? first_node(records, spec.wildcard) : null
  const source = `zone:${apex}`
  const app_hosts = app_host_entries(records, hosts, apex, web, wildcard, defaults)
  return {
    errors: app_hosts.errors,
    entries: [
      ...soa_entries(apex, spec, source),
      ...ns_entries(apex, spec, defaults, source),
      ...apex_entries(apex, web, defaults),
      ...wildcard_entries(apex, wildcard, defaults),
      ...mail_entries(apex, spec, defaults, source),
      ...app_hosts.entries,
      ...acme_entries(apex, spec, defaults, source),
    ],
  }
}

const merge_entries = (apex, derived_entries, explicit_entries) => {
  const errors = []
  const explicit = new Map()
  for (const entry of explicit_entries) {
    const key = record_key(entry.record)
    const previous = explicit.get(key)
    if (!previous) explicit.set(key, entry)
    else if (!same_line(previous.record, entry.record)) errors.push(collision(apex, entry.record))
  }
  const kept = derived_entries.filter((entry) => keep_derived(entry, explicit, apex, errors))
  return { entries: [...kept, ...explicit.values()], errors }
}

const keep_derived = (entry, explicit, apex, errors) => {
  const winner = explicit.get(record_key(entry.record))
  if (!winner) return true
  if (same_line(winner.record, entry.record) || winner.record.shadow === true) return false
  errors.push(collision(apex, entry.record))
  return false
}

const zone_explicit = (zone) =>
  (zone.spec?.records ?? []).map((record) => explicit_entry(to_record(record), `zone:${zone.name}`))

const to_record = (record) => {
  const base = { owner: record.owner, type: record.type, ttl: record.ttl, shadow: record.shadow === true }
  if (record.type === 'A') return { ...base, value: record.value, ptr: record.ptr === true }
  if (record.type === 'MX') return { ...base, ...mx_parts(record.value) }
  if (record.type === 'SRV') return { ...base, ...srv_parts(record.value) }
  return { ...base, value: record.value }
}

const mx_parts = (value) => {
  const [preference, exchange] = String(value).split(' ')
  return { preference: Number(preference), exchange }
}

const srv_parts = (value) => {
  const [priority, weight, port, target] = String(value).split(' ')
  return { priority: Number(priority), weight: Number(weight), port: Number(port), target }
}

const soa_entries = (apex, spec, source) =>
  spec.soa ? [derived_entry({ ...spec.soa, owner: apex, type: 'SOA' }, source)] : []

const ns_entries = (apex, spec, defaults, source) =>
  (spec.ns ?? []).map((value) => derived_entry({ owner: apex, type: 'NS', value, ttl: defaults.ns }, source))

const apex_entries = (apex, node, defaults) =>
  node ? address_entries(apex, node, defaults.record, false, `node:${node.name}`) : []

const wildcard_entries = (apex, node, defaults) =>
  node ? address_entries(`*.${apex}`, node, defaults.wildcard, true, `node:${node.name}`) : []

const mail_entries = (apex, spec, defaults, source) => {
  const mail = spec.mail
  if (!mail?.exchange) return []
  const preference = mail.preference ?? 0
  const ttl = mail.ttl ?? defaults.record
  return [derived_entry({ owner: apex, type: 'MX', exchange: mail.exchange, preference, ttl }, source)]
}

const app_host_entries = (records, hosts, apex, web, wildcard, defaults) => {
  const planned = hosts.flatMap((host) => app_host_entry(records, hosts, host, apex, web, wildcard, defaults))
  return { entries: planned.flatMap((entry) => entry.entries), errors: planned.flatMap((entry) => entry.errors) }
}

const app_host_entry = (records, hosts, { host, app }, apex, web, wildcard, defaults) => {
  if (!within(host, apex)) return NO_PLAN
  const spec = app_spec(records, app)
  if (spec?.enabled === false) return NO_PLAN
  if (spec?.dns === 'alias') return alias_plan(host, app, spec, hosts, web, defaults)
  if (zone_covers(host, apex, wildcard, web)) return planned([])
  return planned(address_entries(host, web, defaults.record, false, `app:${app}`))
}

const zone_covers = (host, apex, wildcard, web) =>
  host === apex || (wildcard != null && web != null && wildcard === web && host.endsWith(`.${apex}`))

const alias_plan = (host, app, spec, hosts, web, defaults) => {
  const primary = primary_host(spec)
  if (!primary) return alias_miss(app)
  if (primary === host) return planned(address_entries(host, web, defaults.record, false, `app:${app}`))
  if (!is_materialised(hosts, app, primary)) return alias_miss(app)
  const record = { owner: host, type: 'CNAME', value: primary, ttl: defaults.record }
  return planned([derived_entry(record, `app:${app}`)])
}

const primary_host = (spec) => SCOPE_ORDER.map((scope) => spec.hosts?.[scope]?.[0]).find(Boolean)

const is_materialised = (hosts, app, host) => hosts.some((entry) => entry.app === app && entry.host === host)

const alias_miss = (app) => ({ entries: [], errors: [alias_error(app)] })

const planned = (entries) => ({ entries, errors: [] })

const alias_error = (app) => ({
  path: `app/${app}/hosts`,
  message: 'alias host has no materialised primary host',
})

const acme_entries = (apex, spec, defaults, source) => {
  const acme = spec.acme
  if (!acme?.primary || acme.primary === apex) return []
  const ttl = acme.ttl ?? defaults.acme
  const owner = `${ACME_PREFIX}${apex}`
  const value = `${ACME_PREFIX}${acme.primary}`
  return [derived_entry({ owner, type: 'CNAME', value, ttl }, source)]
}

const address_entries = (owner, node, ttl, ptr, source) => {
  if (node?.spec?.dynamic === true) return []
  const { v4, v6 } = node?.spec?.addrs ?? {}
  const entries = []
  if (v4) entries.push(derived_entry({ owner, type: 'A', value: v4, ttl, ptr }, source))
  if (v6) entries.push(derived_entry({ owner, type: 'AAAA', value: v6, ttl }, source))
  return entries
}

const with_ephemeral = (compiled_zones, live_zones, ephemeral) => {
  const zones = compiled_zones.map((zone) => ({ apex: zone.apex, records: [...zone.records] }))
  for (const record of ephemeral) {
    const apex = zone_apex(live_zones, record)
    const zone = zones.find((candidate) => bare(candidate.apex) === bare(apex))
    if (zone) zone.records.push(record)
    else zones.push({ apex, records: [record] })
  }
  return zones
}

const zone_apex = (zones, record) =>
  zones.find((zone) => within_bare(record.owner, zone.apex))?.apex ?? owner_apex(record.owner)

const owner_apex = (owner) => (owner.startsWith(ACME_PREFIX) ? owner.slice(ACME_PREFIX.length) : owner)

const within_bare = (owner, apex) => {
  const name = bare(owner)
  const zone = bare(apex)
  return name === zone || name.endsWith(`.${zone}`)
}

const bare = (name) => String(name).replace(/\.$/, '')

const is_ephemeral = (record) => record.type === 'TXT' && record.owner.startsWith(ACME_PREFIX)

const records_of = (zones) => zones.flatMap((zone) => zone.records)

const order_entries = (entries) => {
  const soa = entries.filter((entry) => entry.record.type === 'SOA')
  const rest = entries
    .filter((entry) => entry.record.type !== 'SOA')
    .map((entry) => ({ entry, line: render(entry.record) }))
    .sort((left, right) => (left.line < right.line ? -1 : left.line > right.line ? 1 : 0))
    .map(({ entry }) => entry)
  return [...soa, ...rest]
}

const line_entry = (entry) => ({
  line: render(entry.record),
  owner: entry.record.owner,
  type: entry.record.type,
  origin: entry.origin,
  source: entry.source,
  locked: entry.locked,
})

export const render_record = (record) =>
  emit({ headTtl: 0, zones: [{ apex: record.owner, records: [record] }] }).split('\n')[2]

const render = render_record

const as_zone = (plan) => ({ apex: plan.apex, records: plan.entries.map((entry) => entry.record) })

const derived_entry = (record, source) => ({ record, origin: 'derived', source, locked: true })
const explicit_entry = (record, source) => ({ record, origin: 'explicit', source, locked: false })

const same_line = (left, right) => render(left) === render(right)

const record_key = (record) => `${record.owner.toLowerCase()}|${record.type.toUpperCase()}`

const collision = (apex, record) => ({
  path: `zone/${apex}/records`,
  message: `dns collision on ${record.owner} ${record.type}: explicit record must set shadow: true`,
})

const zone_defaults = (spec) => ({ ...DEFAULT_TTL, ...(spec.defaults ?? {}) })

const head_ttl = (zones) => [...zones].sort(by_name)[0]?.spec?.headTtl ?? 300

const first_node = (records, tag) => records.find((record) => record.kind === 'node' && tags_of(record).includes(tag))

const tags_of = (record) => record.spec?.tags ?? []

const app_spec = (records, name) => records.find((record) => record.kind === 'app' && record.name === name)?.spec

const within = (host, apex) => host === apex || host.endsWith(`.${apex}`)

const by_apex = (left, right) => (left.apex < right.apex ? -1 : left.apex > right.apex ? 1 : 0)

const by_name = (left, right) => (left.name < right.name ? -1 : left.name > right.name ? 1 : 0)

const unique_errors = (errors) => [
  ...new Map(errors.map((error) => [`${error.path}|${error.message}`, error])).values(),
]
