import { SCOPES } from './constants.js'
import { is_object } from './predicates.js'

export const records_of = (records, kind) => records.filter((record) => is_object(record) && record.kind === kind)
export const apps_of = (records) => records_of(records, 'app')
export const zones_of = (records) => records_of(records, 'zone')
export const certs_of = (records) => records_of(records, 'cert')
export const buckets_of = (records) => records_of(records, 'bucket')

export const is_active = (app) => app?.spec?.enabled !== false
export const hosts_map = (app) => (is_object(app?.spec?.hosts) ? app.spec.hosts : {})
export const grants_list = (record) => (Array.isArray(record?.spec?.access?.grants) ? record.spec.access.grants.filter(is_object) : [])
export const grants_of = (records) => [...apps_of(records), ...buckets_of(records)].flatMap((record) =>
  grants_list(record).map((grant) => ({ app: record, grant })),
)

export const node_scopes = (node) => {
  const tags = node?.spec?.tags
  return Array.isArray(tags) ? tags.filter((tag) => SCOPES.includes(tag)) : []
}
