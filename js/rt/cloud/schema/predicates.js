import { BUCKET, CAPABILITY, HTTP_URL, IDENT, LABEL, OCTET, RESERVED, STAMP, TAG } from './constants.js'

export const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)
export const is_text = (value) => typeof value === 'string' && value.length > 0
export const is_string = (value) => typeof value === 'string'
export const is_bool = (value) => typeof value === 'boolean'
export const is_int = (value) => Number.isInteger(value) && value >= 0
export const is_serial = (value) => value === 'auto' || is_int(value)
export const is_port = (value) => Number.isInteger(value) && value >= 1 && value <= 65535

export const is_fqdn = (value) => {
  if (typeof value !== 'string' || value.length > 253) return false
  const name = value.startsWith('*.') ? value.slice(2) : value
  const labels = name.split('.')
  return labels.length >= 2 && labels.every((label) => LABEL.test(label))
}

export const is_wildcard = (value) => typeof value === 'string' && value.startsWith('*.') && is_fqdn(value.slice(2))

export const is_tag = (value) => typeof value === 'string' && TAG.test(value)
export const is_capability = (value) => typeof value === 'string' && CAPABILITY.test(value)
export const is_capability_list = (value) => Array.isArray(value) && value.every(is_capability)
export const is_bucket_name = (value) => typeof value === 'string' && BUCKET.test(value)

export const is_ipv4 = (value) => typeof value === 'string' && value.split('.').length === 4 && value.split('.').every((part) => OCTET.test(part))

export const is_ipv6 = (value) => {
  if (typeof value !== 'string' || !value.includes(':') || value.includes('%')) return false
  const [head, tail, extra] = value.split('::')
  if (extra !== undefined) return false
  const groups = [...(head ? head.split(':') : []), ...(tail ? tail.split(':') : [])]
  const v4 = groups.at(-1)?.includes('.') ?? false
  const count = groups.length + (v4 ? 1 : 0)
  const hex = groups.slice(0, v4 ? -1 : undefined).every((group) => /^[0-9a-f]{1,4}$/.test(group))
  return hex && (v4 ? is_ipv4(groups.at(-1)) : true) && (tail === undefined ? count === 8 : count < 8)
}

export const is_stamp = (value) => typeof value === 'string' && STAMP.test(value)
export const is_http_url = (value) => typeof value === 'string' && HTTP_URL.test(value)
export const is_absolute_path = (value) => typeof value === 'string' && value.startsWith('/')
export const is_bucket_root = (value) => is_absolute_path(value) && !value.split('/').includes('..')
export const is_host_pattern = (value) => value === '*' || is_wildcard(value) || is_fqdn(value)
export const is_challenge = (value) => value === 'dns' || value === 'http'
export const is_dns_mode = (value) => value === 'address' || value === 'alias'
export const is_surface = (value) => value === 'public' || value === 'session' || value === 'mixed'
export const is_account_ref = (value) =>
  typeof value === 'string' && (value.startsWith('/') || HTTP_URL.test(value))
export const is_cert_ref = (value) => value === 'auto' || value === 'none' || (typeof value === 'string' && IDENT.test(value))
export const is_icon = (value) =>
  typeof value === 'string' &&
  value.length > 0 &&
  value.length <= 8192 &&
  (value.startsWith('data:image/') || (value.startsWith('/') && !value.includes(' ')) || HTTP_URL.test(value))
export const is_reserved = (value) => RESERVED.includes(value)

const label = (record) => {
  if (!is_object(record) || typeof record.kind !== 'string' || typeof record.name !== 'string') return '?'
  return `${record.kind}:${record.name}`
}

export const issue = (record, path, message) => ({ record: label(record), path, message })
export const expect = (record, path, value, test, message) => (test(value) ? [] : [issue(record, path, message)])
export const check_optional = (record, path, value, test, message) => (value === undefined ? [] : expect(record, path, value, test, message))
const at = (path, key) => (path ? `${path}.${key}` : key)

export const unknown_fields = (record, path, value, allowed) =>
  Object.keys(value).filter((key) => !allowed.includes(key)).map((key) => issue(record, at(path, key), 'unknown field'))

const check_field = (record, path, value, [test, message, optional]) =>
  optional && value === undefined ? [] : expect(record, path, value, test, message)

export const check_obj = (record, path, value, fields) => {
  if (!is_object(value)) return [issue(record, path, 'must be an object')]
  return [
    ...unknown_fields(record, path, value, Object.keys(fields)),
    ...Object.entries(fields).flatMap(([key, rule]) => check_field(record, `${path}.${key}`, value[key], rule)),
  ]
}

export const check_list = (record, path, list, test, message) => {
  if (!Array.isArray(list)) return [issue(record, path, 'must be an array')]
  return list.flatMap((value, i) => expect(record, `${path}[${i}]`, value, test, message))
}
