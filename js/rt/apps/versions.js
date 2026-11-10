import { readDir, remove, stat } from '../io.js'
import { normalize_dir, normalize_host } from './record.js'

export const DEFAULT_KEEP = 2

const as_empty = () => []
const noop = () => {}
const not_a_dir = () => null

const join = (...parts) => parts.join('/').replace(/\/+/g, '/')

const entry_name = (entry) => (typeof entry === 'string' ? entry : entry.name)

const entry_path = (dir, entry) => (typeof entry === 'string' ? join(dir, entry) : entry.path ?? join(dir, entry.name))

const keep_count = (keep) => (Number.isInteger(keep) && keep > 0 ? keep : DEFAULT_KEEP)

const read_entries = (dir) => Promise.resolve().then(() => readDir(dir)).catch(as_empty)

const stat_dir = (path) =>
  Promise.resolve()
    .then(() => stat(path))
    .then((info) => (info.is_dir === true ? info : null))
    .catch(not_a_dir)

const sanitize_host = (host) => host.replace(/[^a-z0-9.*-]/g, '').replaceAll('*', '_wildcard')

const host_dir = (state, host) => (state.root == null ? null : join(state.root, normalize_host(host)))

const by_newest = (left, right) => right.mtime - left.mtime || right.version.localeCompare(left.version)

const version_dirs = async (dir) => {
  const entries = await read_entries(dir)
  const versions = []
  for (const entry of entries) {
    const version = entry_name(entry)
    if (typeof version !== 'string') continue
    const path = entry_path(dir, entry)
    const info = await stat_dir(path)
    if (info !== null) versions.push({ version, dir: path, mtime: info.mtime ?? 0 })
  }
  return versions.sort(by_newest)
}

const active_version = (state, directory) => {
  for (const [host, entry] of state.routes) {
    if (host === directory || sanitize_host(host) === directory) return entry.version
  }
  return null
}

export async function versions(state, host) {
  const dir = host_dir(state, host)
  if (dir === null) return []
  const entries = await version_dirs(dir)
  return entries.map((entry) => ({ host: normalize_host(host), ...entry }))
}

export async function rollback(state, host) {
  const key = normalize_host(host)
  const current = state.routes.get(key)
  if (current === undefined) return null
  const entries = await versions(state, key)
  const index = entries.findIndex((entry) => entry.version === current.version)
  const target = index === -1 ? entries[0] : entries[index + 1]
  if (target === undefined) return null
  return state.push({ host: key, version: target.version, dir: target.dir, entry: current.entry })
}

export async function gc_versions(state, options = {}) {
  if (state.root == null) return 0
  const keep = keep_count(options.keep)
  const hosts = await read_entries(state.root)
  let removed = 0
  for (const host of hosts) {
    const name = entry_name(host)
    if (typeof name !== 'string') continue
    const dir = entry_path(normalize_dir(state.root), host)
    const info = await stat_dir(dir)
    if (info === null) continue
    const entries = await version_dirs(dir)
    const kept = new Set(entries.slice(0, keep).map((entry) => entry.version))
    const active = active_version(state, name)
    if (active !== null) kept.add(active)
    for (const entry of entries) {
      if (kept.has(entry.version)) continue
      await remove(entry.dir, { recursive: true }).catch(noop)
      removed += 1
    }
  }
  return removed
}
