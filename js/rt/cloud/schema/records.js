import { DERIVED_FIELDS, RECORD_FIELDS, RECORD_TYPES } from './constants.js'
import { check_optional, expect, is_bool, is_fqdn, is_int, is_object, is_string, issue } from './predicates.js'

export const record_key = (record) => `${record?.kind ?? ''}:${record?.name ?? ''}`

export const find_record = (records, kind, name) => records.find((record) => record?.kind === kind && record?.name === name) ?? null

export const check_records = (record, records) => {
  if (records === undefined) return []
  if (!Array.isArray(records)) return [issue(record, 'spec.records', 'records must be an array')]
  return records.flatMap((entry, i) => check_record_entry(record, entry, `spec.records[${i}]`))
}

const check_record_entry = (record, entry, path) => {
  if (!is_object(entry)) return [issue(record, path, 'record must be an object')]
  return [
    ...check_record_fields(record, entry, path),
    ...expect(record, `${path}.owner`, entry.owner, is_fqdn, 'not an fqdn'),
    ...expect(record, `${path}.type`, entry.type, (value) => RECORD_TYPES.includes(value), 'not a record type'),
    ...expect(record, `${path}.value`, entry.value, is_string, 'value must be a string'),
    ...check_optional(record, `${path}.ttl`, entry.ttl, is_int, 'ttl must be a non-negative integer'),
    ...check_optional(record, `${path}.ptr`, entry.ptr, is_bool, 'ptr must be a boolean'),
    ...check_optional(record, `${path}.shadow`, entry.shadow, is_bool, 'shadow must be a boolean'),
  ]
}

const check_record_fields = (record, entry, path) => [
  ...DERIVED_FIELDS.filter((key) => key in entry).map((key) => issue(record, `${path}.${key}`, 'derived fields are read-only')),
  ...Object.keys(entry).filter((key) => !RECORD_FIELDS.includes(key) && !DERIVED_FIELDS.includes(key)).map((key) => issue(record, `${path}.${key}`, 'unknown field')),
]
