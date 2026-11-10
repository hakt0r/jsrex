import { SCOPES } from '../schema/constants.js'
import { parse } from './parse.js'

const DEFAULT_TTL = { record: 43200, txt: 600, ns: 43200, wildcard: 43200, acme: 300 }
const ACME_PREFIX = '_acme-challenge.'
const WEB_TAG = '@web'
const WEB_TAGS = ['@web', SCOPES[0]]
const WEB_RDNS = 'ns1.infra.example'
const WEB_URL = 'https://hazel.example'

export const seed_dns = (text) => {
  const { headTtl, zones } = parse(text)
  const primary = acme_primary(zones)
  const web = web_addrs(zones)
  const records = [...web_nodes(zones), ...zones.map((zone) => zone_record(zone, headTtl, primary, web))]
  return { records, hosts: [] }
}

const zone_record = (zone, headTtl, primary, web) => ({
  kind: 'zone',
  name: zone.apex,
  spec: {
    managed: 'cloud',
    headTtl,
    soa: soa_spec(zone),
    ns: ns_spec(zone),
    mail: mail_spec(zone),
    wildcard: wildcard_tag(zone, web),
    acme: acme_spec(zone, primary),
    defaults: defaults_spec(zone),
    records: explicit_records(zone, web, primary),
  },
})

const web_nodes = (zones) => {
  const nodes = new Map()
  for (const zone of zones) {
    const { v4, v6 } = apex_addrs(zone)
    if (!v4 && !v6) continue
    const key = `${v4 ?? ''}|${v6 ?? ''}`
    if (!nodes.has(key)) nodes.set(key, node_record(nodes.size, v4, v6))
  }
  return [...nodes.values()]
}

const node_record = (index, v4, v6) => ({
  kind: 'node',
  name: index === 0 ? 'node1' : `node1${index + 1}`,
  spec: { tags: WEB_TAGS, addrs: node_addrs(v4, v6), rdns: WEB_RDNS, url: WEB_URL },
})

const node_addrs = (v4, v6) => {
  const addrs = {}
  if (v4) addrs.v4 = v4
  if (v6) addrs.v6 = v6
  return addrs
}

const web_addrs = (zones) => {
  for (const zone of zones) {
    const addrs = apex_addrs(zone)
    if (addrs.v4 || addrs.v6) return addrs
  }
  return {}
}

const apex_addrs = (zone) => ({
  v4: zone.records.find((record) => record.type === 'A' && record.owner === zone.apex)?.value,
  v6: zone.records.find((record) => record.type === 'AAAA' && record.owner === zone.apex)?.value,
})

const soa_spec = (zone) => {
  const record = zone.records.find((candidate) => candidate.type === 'SOA')
  if (!record) return undefined
  const { mname, rname, serial, refresh, retry, expire, minimum } = record
  return { mname, rname, serial, refresh, retry, expire, minimum }
}

const ns_spec = (zone) => zone.records.filter((record) => record.type === 'NS').map((record) => record.value)

const mail_spec = (zone) => {
  const record = zone.records.find((candidate) => candidate.type === 'MX')
  if (!record) return undefined
  return { exchange: record.exchange, preference: record.preference, ttl: record.ttl }
}

const wildcard_tag = (zone, web) => {
  if (!web.v4 && !web.v6) return undefined
  const owner = `*.${zone.apex}`
  const a = zone.records.find((record) => record.type === 'A' && record.owner === owner)
  const aaaa = zone.records.find((record) => record.type === 'AAAA' && record.owner === owner)
  if (a?.ptr !== true) return undefined
  if (a?.value !== web.v4 || aaaa?.value !== web.v6) return undefined
  return WEB_TAG
}

const acme_spec = (zone, primary) => {
  if (!primary) return undefined
  const owner = `${ACME_PREFIX}${zone.apex}`
  const record = zone.records.find((candidate) => candidate.type === 'CNAME' && candidate.owner === owner)
  if (!record && zone.apex !== primary) return undefined
  return { primary, ttl: record?.ttl ?? DEFAULT_TTL.acme }
}

const acme_primary = (zones) => {
  for (const zone of zones) {
    for (const record of zone.records) {
      if (record.type === 'CNAME' && record.owner.startsWith(ACME_PREFIX)) return record.value.slice(ACME_PREFIX.length)
    }
  }
  return undefined
}

const defaults_spec = (zone) => ({
  record: ttl_of(zone, address_ttl) ?? DEFAULT_TTL.record,
  txt: ttl_of(zone, (record) => record.type === 'TXT') ?? DEFAULT_TTL.txt,
  ns: ttl_of(zone, (record) => record.type === 'NS') ?? DEFAULT_TTL.ns,
  wildcard:
    ttl_of(zone, (record) => record.type === 'A' && record.owner === `*.${zone.apex}`) ?? DEFAULT_TTL.wildcard,
  acme:
    ttl_of(zone, (record) => record.type === 'CNAME' && record.owner === `${ACME_PREFIX}${zone.apex}`) ??
    DEFAULT_TTL.acme,
})

const address_ttl = (record) =>
  ['A', 'AAAA', 'MX', 'CNAME'].includes(record.type) && !record.owner.startsWith(ACME_PREFIX)

const ttl_of = (zone, predicate) => zone.records.find((record) => predicate(record) && record.ttl != null)?.ttl

const explicit_records = (zone, web, primary) => {
  const wildcard = wildcard_tag(zone, web)
  return zone.records.flatMap((record) =>
    is_derived(zone, record, web, wildcard, primary) ? [] : [graph_record(record)]
  )
}

const is_derived = (zone, record, web, wildcard, primary) => {
  if (record.type === 'SOA' || record.type === 'NS' || record.type === 'MX') return true
  if (is_derived_apex(zone, record, web)) return true
  if (wildcard && record.owner === `*.${zone.apex}` && (record.type === 'A' || record.type === 'AAAA')) return true
  return is_derived_acme(zone, record, primary)
}

const is_derived_apex = (zone, record, web) =>
  record.owner === zone.apex &&
  ((record.type === 'A' && record.value === web.v4) || (record.type === 'AAAA' && record.value === web.v6))

const is_derived_acme = (zone, record, primary) =>
  primary !== undefined &&
  record.type === 'CNAME' &&
  record.owner === `${ACME_PREFIX}${zone.apex}` &&
  record.value === `${ACME_PREFIX}${primary}`

const graph_record = (record) => {
  const base = { owner: record.owner, type: record.type, ttl: record.ttl }
  if (record.type === 'A') return { ...base, value: record.value, ptr: record.ptr === true, shadow: true }
  if (record.type === 'AAAA') return { ...base, value: record.value, shadow: true }
  return { ...base, value: graph_value(record) }
}

const graph_value = (record) => {
  if (record.type === 'SRV') return `${record.priority} ${record.weight} ${record.port} ${record.target}`
  return record.value
}
