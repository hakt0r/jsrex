import { fetch } from '../../http.js'

const STATIC = () => /\b(?:import|export)\s*(?:[^'"]*?\bfrom\s*)?(['"])([^'"]+)\1/g
const DYNAMIC = () => /\bimport\s*\(\s*(['"])([^'"]+)\1\s*\)/g
const PASSTHROUGH = /^(?:data|blob|node):/
const URL_LIKE = /^(?:\.{0,2}\/|https?:)/
const MAX_MODULES = 4000

const the_error = (error) => error

export const vendor_graph = async (options) => {
  const entry = await fetch_module(options.url)
  const root = clean_root(root_of(entry.url) ?? package_root_of(entry.text) ?? fallback_root(options))
  if (root === '') throw new Error('vendor: cannot derive a package directory for ' + options.url)
  const state = { protocol: options.protocol, root, files: new Map(), by_url: new Map(), count: 0 }
  const path = 'vendor/' + options.protocol + '/' + root + '/' + entry_name(options.subpath)
  state.by_url.set(entry.url, path)
  await process(state, entry, path)
  return { entry: path, url: entry.url, files: state.files }
}

const process = async (state, module, path) => {
  const replacements = new Map()
  for (const spec of collect(module.text)) {
    const target = await ensure(state, spec, module.url, path)
    if (target !== null) replacements.set(spec, target)
  }
  state.files.set(path, apply(module.text, replacements))
}

const ensure = async (state, spec, base_url, from_path) => {
  if (PASSTHROUGH.test(spec)) return null
  if (!URL_LIKE.test(spec)) throw new Error('vendor: unsupported bare import `' + spec + '` in ' + base_url)
  const url = new URL(spec, base_url).href
  const known = state.by_url.get(url)
  if (known !== undefined) return relative(from_path, known)
  state.count += 1
  if (state.count > MAX_MODULES) throw new Error('vendor: module graph exceeds ' + MAX_MODULES + ' modules')
  const path = local_path(state, url)
  state.by_url.set(url, path)
  const module = await fetch_module(url)
  state.by_url.set(module.url, path)
  await process(state, module, path)
  return relative(from_path, path)
}

const local_path = (state, url) => {
  const parsed = new URL(url)
  const pathname = decode_uri(parsed.pathname)
  const root = package_root_in(pathname)
  const base =
    root === null
      ? 'vendor/' + state.protocol + '/_shared/' + parsed.host
      : 'vendor/' + state.protocol + '/' + clean_root(root)
  const rest = root === null ? pathname.slice(1) : pathname.slice(root.length + 1)
  return base + '/' + file_name(rest, parsed.search)
}

const package_root_in = (pathname) => {
  const parts = pathname.split('/').filter((part) => part !== '')
  if (parts[0]?.startsWith('@') && parts[1]?.includes('@')) return parts[0] + '/' + parts[1]
  if (parts[0] !== undefined && parts[0].includes('@')) return parts[0]
  return null
}

const package_root_of = (text) => {
  const match = text.match(/\/(@[^/"'\s]+\/[^/"'\s]+@[^/"'\s]+|[^/@"'\s]+@[^/"'\s]+)\//)
  return match === null ? null : match[1]
}

const root_of = (url) => package_root_in(decode_uri(new URL(url).pathname))

const clean_root = (root) =>
  root
    .split('/')
    .filter((part) => part !== '' && part !== '.' && part !== '..')
    .join('/')

const fallback_root = (options) =>
  options.version === '' ? options.name : options.name + '@' + options.version

const entry_name = (subpath) =>
  subpath === '' ? 'entry.js' : 'entry-' + subpath.replace(/[^A-Za-z0-9._-]+/g, '_') + '.js'

const file_name = (rest, search) => {
  const clean = rest.split('/').filter((part) => part !== '' && part !== '.' && part !== '..').join('/')
  const base = clean === '' ? 'index' : clean
  const named = /\.[A-Za-z0-9]+$/.test(base) ? base : base + '.js'
  return search === '' ? named : named.replace(/(\.[A-Za-z0-9]+)$/, '.' + hash(search) + '$1')
}

const relative = (from, to) => {
  const from_parts = from.split('/').slice(0, -1)
  const to_parts = to.split('/')
  let same = 0
  while (same < from_parts.length && same < to_parts.length - 1 && from_parts[same] === to_parts[same]) same += 1
  const up = new Array(from_parts.length - same).fill('..')
  const path = [...up, ...to_parts.slice(same)].join('/')
  return path.startsWith('.') ? path : './' + path
}

const collect = (text) => {
  const specs = new Set()
  for (const match of text.matchAll(STATIC())) specs.add(match[2])
  for (const match of text.matchAll(DYNAMIC())) specs.add(match[2])
  return [...specs]
}

const apply = (text, replacements) => {
  let out = text
  for (const [spec, target] of replacements) out = rewrite(out, spec, target)
  return out
}

const rewrite = (text, spec, target) =>
  text
    .replace(STATIC(), (full, quote, found) => (found === spec ? swap(full, quote, spec, target) : full))
    .replace(DYNAMIC(), (full, quote, found) => (found === spec ? swap(full, quote, spec, target) : full))

const swap = (full, quote, spec, target) => {
  const needle = quote + spec + quote
  const at = full.lastIndexOf(needle)
  if (at < 0) return full
  return full.slice(0, at) + quote + target + quote + full.slice(at + needle.length)
}

const fetch_module = async (url) => {
  const response = await fetch(url).catch(the_error)
  if (response instanceof Error) throw new Error('vendor: fetch failed for ' + url + ': ' + response.message)
  if (!response.ok) throw new Error('vendor: ' + response.status + ' for ' + url)
  const text = await response.text().catch(the_error)
  if (text instanceof Error) throw new Error('vendor: cannot read ' + url + ': ' + text.message)
  return { url: response.url || url, text }
}

const decode_uri = (path) => {
  try {
    return decodeURIComponent(path)
  } catch (error) {
    return path
  }
}

const hash = (value) => {
  let hash = 0x811c9dc5
  for (const ch of value) {
    hash ^= ch.codePointAt(0)
    hash = Math.imul(hash, 0x01000193) >>> 0
  }
  return hash.toString(36)
}
