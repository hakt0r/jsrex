import { derived_candidates, find_record, materialise } from './schema.js'
import { plan_dns } from './derive/index.js'
import { node_of } from './plan.js'

const key_of = (record) => `${String(record.owner).toLowerCase()}|${String(record.type).toUpperCase()}`
const apps_of = (records) => records.filter((record) => record?.kind === 'app')

const zone_of = (records, apex) => find_record(records, 'zone', apex)

const derived_keys = (records, apex) => {
  const node = node_of(records)
  const hosts = node === null ? [] : materialise(records, node)
  const single = records.filter((record) => record.kind !== 'zone' || record.name === apex)
  const lines = plan_dns(single, hosts).lines.filter((line) => line.origin === 'derived')
  return new Set(lines.map((line) => key_of({ owner: line.owner, type: line.type })))
}

const candidate_keys = (records, zone) =>
  new Set(derived_candidates(zone, apps_of(records), node_of(records)).map(key_of))

const normalized = (entry) => ({
  ...entry,
  owner: String(entry.owner).toLowerCase(),
  type: String(entry.type).toUpperCase(),
})

const shadowed = (entry, candidates) =>
  candidates.has(key_of(entry)) ? { ...entry, shadow: true } : entry

export const set_zone_record = async (store, apex, entry) => {
  const records = await store.list()
  const zone = zone_of(records, apex)
  if (zone === null) return { ok: false, code: 'not_found', message: `no zone ${apex}` }
  const value = normalized(entry)
  if (derived_keys(records, apex).has(key_of(value))) return refused(value)
  const next = [...(zone.spec?.records ?? []).filter((record) => key_of(record) !== key_of(value)), shadowed(value, candidate_keys(records, zone))]
  return save(store, zone, next)
}

export const remove_zone_record = async (store, apex, owner, type) => {
  const records = await store.list()
  const zone = zone_of(records, apex)
  if (zone === null) return { ok: false, code: 'not_found', message: `no zone ${apex}` }
  const key = key_of({ owner, type })
  if (derived_keys(records, apex).has(key)) return refused({ owner, type })
  const next = (zone.spec?.records ?? []).filter((record) => key_of(record) !== key)
  return save(store, zone, next)
}

const save = async (store, zone, records) => {
  const result = await store.put({ ...zone, spec: { ...zone.spec, records } })
  if (result.ok === false) return { ok: false, code: 'invalid', message: result.errors?.[0]?.message ?? 'invalid record', errors: result.errors }
  return { ok: true, record: result }
}

const refused = (entry) => ({
  ok: false,
  code: 'derived',
  message: `${entry.type} ${entry.owner} is derived; change the app, node or zone field behind it`,
})
