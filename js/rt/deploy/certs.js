import { identitySpec } from '../http/tls.js'
import { readDir, readFile } from '../io.js'

const DEFAULT_HOST_PATTERN = /^(\*\.)?([a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)*[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/
const CERT_EXTENSIONS = ['pem', 'crt']
const the_error = (error) => error

/**
 * A directory-backed store of per-host TLS identities.
 *
 * A host is discovered at `<dir>/<host>.pem` (or `<dir>/<host>.crt`) plus
 * `<dir>/<host>.key`; a wildcard `*.example.com` lives at
 * `_wildcard.example.com.*`, matching deploy staging. `bind(host)` installs the
 * identity through `server.setIdentities` without rebinding the listener.
 *
 * `default` is kept separate from the per-host set: the runtime op replaces only
 * SNI identities, so the no-SNI default is fixed when the listener is bound.
 * Pass it to `serve({ tls: { default } })` yourself; `default()` returns it.
 *
 * In `strict` mode a missing certificate throws. Otherwise `onError` is called
 * and the result is `{ host, bound: false }`; a wrong identity is never bound.
 */
export function createCertStore(options = {}) {
  const dir = normalize_dir(options.dir)
  const strict = options.strict === true
  const pattern = options.hostPattern ?? DEFAULT_HOST_PATTERN
  const onError = typeof options.onError === 'function' ? options.onError : null
  const default_identity = options.default == null ? null : as_default(options.default)
  let entries = new Map()
  let handle = null

  const identities = () => entries_of(entries)
  const list = () => [...entries.keys()]

  const commit = (next) => {
    const unchanged = same_entries(entries, next)
    entries = next
    if (handle !== null && !unchanged) handle.setIdentities(entries_of(next))
  }

  const report = (host, error) => {
    if (strict) throw error
    if (onError !== null) onError(error)
    return { host, bound: false }
  }

  const missing = (host) =>
    report(host, new Error(`certs: no certificate for ${host}: expected ${expected(dir, host)}`))

  const rejected = (host) => report(host, new TypeError(`certs: host ${host} does not match hostPattern`))

  const attach = (server) => {
    if (server == null || typeof server.setIdentities !== 'function') {
      throw new TypeError('certs: attach(server) needs a server handle with setIdentities')
    }
    handle = server
    handle.setIdentities(identities())
    return store
  }

  const bind = async (host) => {
    const name = normalize_host(host)
    if (!matches(pattern, name)) return rejected(name)
    const wildcard = wildcard_of(name)
    if (wildcard !== null && entries.has(wildcard)) return { host: name, bound: true }
    const loaded = (await load(dir, name)) ?? (wildcard === null ? null : await load(dir, wildcard))
    if (loaded === null) return missing(name)
    commit(new Map(entries).set(name, loaded))
    return { host: name, bound: true }
  }

  const unbind = async (host) => {
    const name = normalize_host(host)
    const next = new Map(entries)
    if (next.delete(name)) commit(next)
    return { host: name, bound: false }
  }

  const reload = async () => {
    const hosts = list()
    const next = new Map()
    const failed = []
    for (const host of hosts) {
      const loaded = await load(dir, host)
      if (loaded === null) failed.push(host)
      next.set(host, loaded ?? entries.get(host))
    }
    if (strict && failed.length > 0) {
      throw new Error(`certs: reload failed for ${failed.join(', ')}`)
    }
    commit(next)
    if (failed.length > 0) onError?.(new Error(`certs: kept the previous identity for ${failed.join(', ')}`))
    return { reloaded: failed.length === 0, hosts, failed }
  }

  const sync = async (options = {}) => {
    const found = await scan(dir, pattern, onError, strict).catch(the_error)
    if (found instanceof Error) return { added: [], removed: [], failed: [found.message], hosts: list() }
    const next = new Map()
    const added = []
    const failed = []
    for (const host of found) {
      const loaded = await load(dir, host)
      if (loaded === null) {
        failed.push(host)
        if (entries.has(host)) next.set(host, entries.get(host))
        continue
      }
      next.set(host, loaded)
      if (!entries.has(host)) added.push(host)
    }
    const removed = []
    for (const [host, entry] of entries) {
      if (next.has(host)) continue
      if (options.prune === false) next.set(host, entry)
      else removed.push(host)
    }
    if (strict && failed.length > 0) throw new Error(`certs: sync failed for ${failed.join(', ')}`)
    commit(next)
    if (failed.length > 0) onError?.(new Error(`certs: could not load ${failed.join(', ')}`))
    return { added, removed, failed, hosts: list() }
  }

  const defaultIdentity = () => (default_identity === null ? null : copy_identity(default_identity))

  const store = { attach, bind, unbind, reload, sync, list, identities, default: defaultIdentity }
  return store
}

const same_entry = (left, right) =>
  left?.identity?.cert === right?.identity?.cert && left?.identity?.key === right?.identity?.key

const same_entries = (left, right) => {
  if (left.size !== right.size) return false
  for (const [host, entry] of left) {
    if (!right.has(host) || !same_entry(entry, right.get(host))) return false
  }
  return true
}

const wildcard_of = (host) => {
  const dot = host.indexOf('.')
  return dot === -1 ? null : `*.${host.slice(dot + 1)}`
}

const normalize_dir = (dir) => {
  if (typeof dir !== 'string' || dir === '') throw new TypeError('certs: dir must be a non-empty path')
  return dir === '/' ? dir : dir.replace(/\/+$/, '')
}

const normalize_host = (host) => {
  if (typeof host !== 'string') throw new TypeError('certs: host must be a string')
  const name = host.trim().toLowerCase().replace(/\.$/, '')
  if (name === '') throw new TypeError('certs: host must not be empty')
  return name
}

const matches = (pattern, host) => {
  if (pattern instanceof RegExp) {
    pattern.lastIndex = 0
    return pattern.test(host)
  }
  if (typeof pattern === 'function') return pattern(host) === true
  throw new TypeError('certs: hostPattern must be a RegExp or a function')
}

const as_default = (entry) => {
  const identity = identitySpec(entry, 'default')
  if (identity.cert != null) return { cert: identity.cert, key: identity.key }
  return { certPath: identity.certPath, keyPath: identity.keyPath }
}

const entries_of = (map) =>
  [...map.values()].map((entry) => copy_identity(entry.identity))

const copy_identity = (identity) =>
  identity.names == null ? { ...identity } : { ...identity, names: [...identity.names] }

const join = (...parts) => parts.join('/').replace(/\/+/g, '/')

const safe_stem = (host) => {
  const stem = host.replaceAll('*', '_wildcard')
  if (stem === '' || stem === '.' || stem === '..' || /[/\\\0]/.test(stem)) {
    throw new TypeError(`certs: invalid host ${host}`)
  }
  return stem
}

const expected = (dir, host) => {
  const stem = safe_stem(host)
  const certs = CERT_EXTENSIONS.map((extension) => join(dir, `${stem}.${extension}`))
  return `${certs.join(' or ')} and ${join(dir, `${stem}.key`)}`
}

const load = async (dir, host) => {
  const stem = safe_stem(host)
  const keyPath = join(dir, `${stem}.key`)
  for (const extension of CERT_EXTENSIONS) {
    const certPath = join(dir, `${stem}.${extension}`)
    const cert = await read_text(certPath).catch(the_error)
    if (cert instanceof Error) continue
    const key = await read_text(keyPath).catch(the_error)
    if (key instanceof Error) return null
    return { identity: { names: [host], cert, key }, certPath, keyPath }
  }
  return null
}

const read_text = (path) => {
  if (typeof globalThis.core?.op === 'function') return readFile(path, { encoding: 'utf8' })
  return node_read(path)
}

const scan = async (dir, pattern, onError, strict) => {
  const listed = await list_dir(dir)
  const hosts = []
  for (const entry of listed) {
    const name = typeof entry === 'string' ? entry : entry?.name
    if (typeof name !== 'string') continue
    const extension = name.slice(name.lastIndexOf('.') + 1).toLowerCase()
    if (!CERT_EXTENSIONS.includes(extension)) continue
    const stem = name.slice(0, name.lastIndexOf('.'))
    const host = stem.startsWith('_wildcard.') ? `*${stem.slice('_wildcard'.length)}` : stem
    if (!matches(pattern, host)) {
      if (strict) throw new TypeError(`certs: host ${host} does not match hostPattern`)
      onError?.(new TypeError(`certs: ignoring ${name}: host does not match hostPattern`))
      continue
    }
    if (!hosts.includes(host)) hosts.push(host)
  }
  return hosts
}

const list_dir = async (dir) => {
  if (typeof globalThis.core?.op === 'function') return Promise.resolve().then(() => readDir(dir))
  return node_list(dir)
}

const node_list = async (dir) => {
  const fs = await import('node:fs/promises')
  return fs.readdir(dir)
}

const node_read = async (path) => {
  const fs = await import('node:fs/promises')
  return fs.readFile(path, 'utf8')
}
