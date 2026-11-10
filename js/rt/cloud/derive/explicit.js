import { render_record } from './dns.js'
import { parse } from './parse.js'

const bare = (name) => String(name ?? '').toLowerCase().replace(/\.$/, '')

const mx_value = (record) => `${record.preference} ${record.exchange}`
const srv_value = (record) => `${record.priority} ${record.weight} ${record.port} ${record.target}`

export const explicit_records_from_zone = (text, apex, derived_lines, candidate_keys = new Set()) => {
  const zone = parse(text).zones.find((candidate) => bare(candidate.apex) === bare(apex))
  if (zone === undefined) return null
  const derived = new Set(derived_lines)
  return zone.records
    .filter((record) => !derived.has(render_record(record)))
    .map((record) => to_graph_record(record, candidate_keys))
}

const to_graph_record = (record, candidate_keys) => {
  const base = {
    owner: record.owner,
    type: record.type,
    shadow: candidate_keys.has(record_key(record)),
  }
  if (Number.isInteger(record.ttl)) base.ttl = record.ttl
  if (record.type === 'A') return { ...base, value: record.value, ptr: record.ptr === true }
  if (record.type === 'MX') return { ...base, value: mx_value(record) }
  if (record.type === 'SRV') return { ...base, value: srv_value(record) }
  return { ...base, value: record.value }
}

const record_key = (record) => `${bare(record.owner)}|${record.type}`

export const candidate_keys = (candidates) =>
  new Set(candidates.map((candidate) => `${bare(candidate.owner)}|${candidate.type}`))
