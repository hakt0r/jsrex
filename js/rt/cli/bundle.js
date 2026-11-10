import { readDir, readFile, stat } from '../io.js'
import { fetch } from '../http.js'
import { packBundle } from '../deploy/bundle.js'

const IGNORED = new Set(['.git', 'node_modules', '__jsrex_app.js'])
const HARNESS_FILE = '__jsrex_app.js'
const UPLOAD_CHUNK = 256 * 1024
const STREAM_UPLOAD_MIN = 4 * 1024 * 1024
const as_empty = () => ''
const as_empty_array = () => []
const as_false = () => false

export const collect_files = async (dir, prefix = '') => {
  const entries = await Promise.resolve().then(() => readDir(dir)).catch(as_empty_array)
  const files = []
  for (const entry of entries) files.push(...(await walk_entry(entry, dir, prefix)))
  return files
}

export const by_path = (left, right) => (left.path < right.path ? -1 : left.path > right.path ? 1 : 0)

export const require_entry = (files, entry) => {
  if (!files.some((file) => file.path === entry)) throw new Error('bundle: entry not found: ' + entry)
}

export const push_bundle = async ({ endpoint, host, entry, dir, token, files = null }) => {
  const list = (files ?? (await collect_files(dir))).sort(by_path)
  require_entry(list, entry)
  const bundle = await packBundle({ host, entry, files: list })
  const response = await fetch(endpoint, {
    method: 'POST',
    headers: { authorization: 'Bearer ' + token, 'content-type': 'application/x-jsrex-bundle' },
    body: upload_body(bundle),
    timeoutMs: 600000,
  })
  if (!response.ok) throw await failure(response)
  return response
}

const upload_body = (bundle) =>
  bundle.length < STREAM_UPLOAD_MIN ? bundle : chunk_stream(bundle)

const chunk_stream = (bytes) =>
  new globalThis.ReadableStream({
    start(controller) {
      for (let at = 0; at < bytes.length; at += UPLOAD_CHUNK) {
        controller.enqueue(bytes.subarray(at, at + UPLOAD_CHUNK))
      }
      controller.close()
    },
  })

const walk_entry = async (entry, dir, prefix) => {
  const name = entry_name(entry)
  const relative = prefix === '' ? name : prefix + '/' + name
  const path = entry_path(entry, dir)
  if (await is_directory(path)) return IGNORED.has(name) ? [] : collect_files(path, relative)
  if (prefix === '' && name === HARNESS_FILE) return []
  return [{ path: relative, bytes: new Uint8Array(await readFile(path)) }]
}

const entry_name = (entry) => (typeof entry === 'string' ? entry : entry.name)
const entry_path = (entry, dir) =>
  typeof entry === 'string' ? posix_join(dir, entry) : entry.path ?? posix_join(dir, entry.name)
const is_directory = (path) => stat(path).then(is_dir_stat).catch(as_false)
const is_dir_stat = (info) => Boolean(info?.isDir ?? info?.isDirectory ?? info?.is_dir)
const posix_join = (...parts) => parts.join('/').replace(/\/+/g, '/')

const failure = async (response) =>
  new Error('deploy failed: ' + response.status + ' ' + (await response.text().catch(as_empty)))
