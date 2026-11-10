import { ENVELOPE_FIELDS, IDENT, KINDS } from './constants.js'
import { check_obj, check_optional, expect, is_bool, is_int, is_object, is_stamp, is_text, issue, unknown_fields } from './predicates.js'
import { check_spec } from './specs.js'

export const validate_record = (record) => {
  const errors = [...check_envelope(record), ...spec_errors(record)]
  return errors.length === 0 ? { ok: true, record } : { ok: false, errors }
}

const check_envelope = (record) => {
  if (!is_object(record)) return [issue(record, '', 'record must be an object')]
  return [
    ...check_ident(record),
    ...expect(record, 'revision', record.revision, is_int, 'revision must be an integer >= 0'),
    ...check_optional(record, 'pinned', record.pinned, is_bool, 'pinned must be a boolean'),
    ...check_updated(record, record.updated),
    ...expect(record, 'spec', record.spec, is_object, 'spec must be an object'),
    ...unknown_fields(record, '', record, ENVELOPE_FIELDS),
  ]
}

const check_ident = (record) => [
  ...(KINDS.includes(record.kind) ? [] : [issue(record, 'kind', is_text(record.kind) ? `unknown kind ${record.kind}` : 'kind is required')]),
  ...(is_text(record.name) && IDENT.test(record.name) && record.name.length <= 64 ? [] : [issue(record, 'name', 'not an identifier')]),
]

const check_updated = (record, updated) => {
  if (!is_object(updated)) return [issue(record, 'updated', 'updated is required')]
  return check_obj(record, 'updated', updated, { at: [is_stamp, 'not an ISO 8601 UTC timestamp'], by: [is_text, 'updated.by is required'] })
}

const spec_errors = (record) => (is_object(record) && is_object(record.spec) ? check_spec(record) : [])
