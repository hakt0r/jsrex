const PORT_SUFFIX = /:\d+$/
const TRAILING_DOT = /\.$/
const DECODER = new TextDecoder()

const fail = (message) => {
  throw new TypeError(`rt:apps: ${message}`)
}

const require_text = (value, label) => {
  if (typeof value !== 'string' || value.length === 0) fail(`${label} must be a non-empty string`)
  return value
}

export const normalize_dir = (path) => path.replace(/\/+$/, '') || '/'

const inside = (root, dir) => {
  if (root == null) return true
  const base = normalize_dir(root)
  return dir === base || dir.startsWith(base === '/' ? '/' : `${base}/`)
}

const normalize_entry = (entry) => {
  const text = require_text(entry, 'entry').replace(/\\/g, '/')
  if (text.startsWith('/') || text.split('/').includes('..')) fail('entry must be a relative path without ".."')
  return text
}

export const normalize_host = (host) =>
  String(host ?? '')
    .trim()
    .toLowerCase()
    .replace(PORT_SUFFIX, '')
    .replace(TRAILING_DOT, '')

export const normalize_record = (record = {}, root = null) => {
  const host = normalize_host(require_text(record.host, 'host'))
  if (host.length === 0) fail('host must be non-empty')
  const version = require_text(record.version, 'version')
  const entry = normalize_entry(record.entry)
  const dir = normalize_dir(require_text(record.dir, 'dir'))
  if (!dir.startsWith('/')) fail('dir must be absolute')
  if (!inside(root, dir)) fail('dir must be inside root')
  return { host, version, dir, entry }
}

export const record_of = ({ host, version, dir, entry }) => ({ host, version, dir, entry })

export const parse_record = (bytes, root = null) => {
  if (bytes == null) return null
  try {
    return normalize_record(JSON.parse(DECODER.decode(bytes)), root)
  } catch {
    return null
  }
}

const channel_host = (host) => host.replace(/[^A-Za-z0-9.-]/g, '_')
const channel_version = (version) => version.replace(/[^A-Za-z0-9-]/g, '_')

export const channel_base = (host, version) => `jsrex-app-${channel_host(host)}-${channel_version(version)}`

export const allocate_channel = (base, live) => {
  if (!live.has(base)) return base
  let counter = 2
  while (live.has(`${base}-${counter}`)) counter += 1
  return `${base}-${counter}`
}
