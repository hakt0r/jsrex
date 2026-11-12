import { readDir, readFile } from '../io.js'

const DOCS = 'docs'
const MIME = 'text/markdown'
const SCHEME = 'jsrex://'
const MAX_DEPTH = 2
const the_error = (error) => error
const as_empty_list = () => []

const docs_root = (options) => options.root + '/' + DOCS
const is_doc = (name) => name.endsWith('.md')
const is_safe = (segment) => /^[A-Za-z0-9._-]+$/.test(segment) && segment !== '.' && segment !== '..'
const name_of = (entry) => (typeof entry === 'string' ? entry : entry.name)
const kind_of = (entry) => (typeof entry === 'string' ? null : entry.kind)

const read_entries = (path) => Promise.resolve().then(() => readDir(path)).catch(as_empty_list)

const walk = async (dir, prefix, depth) => {
  if (depth > MAX_DEPTH) return []
  const entries = await read_entries(dir)
  const parts = await Promise.all(entries.map((entry) => visit(dir, prefix, depth, entry)))
  return parts.flat()
}

const visit = async (dir, prefix, depth, entry) => {
  const name = name_of(entry)
  if (name === undefined || name.startsWith('.')) return []
  const relative = prefix === '' ? name : prefix + '/' + name
  const kind = kind_of(entry)
  if (kind === 'dir') return walk(dir + '/' + name, relative, depth + 1)
  if (kind === 'file' || (kind === null && is_doc(name))) return is_doc(name) ? [relative] : []
  return kind === null ? walk(dir + '/' + name, relative, depth + 1) : []
}

export const list_docs = async (options) => {
  const files = await walk(docs_root(options), '', 0)
  return files.sort().map((relative) => ({
    uri: SCHEME + relative,
    name: relative,
    mimeType: MIME,
  }))
}

const normalize = (topic) => {
  if (typeof topic !== 'string' || topic.trim() === '') return null
  const segments = topic.replace(/\.md$/, '').split('/')
  return segments.every(is_safe) && segments.length > 0 ? segments.join('/') + '.md' : null
}

export const read_doc = async (options, topic) => {
  const relative = normalize(topic)
  if (relative === null) return new Error('jsrex_docs needs a topic such as api/net or guides/streaming')
  return readFile(docs_root(options) + '/' + relative, { encoding: 'utf8' }).catch(the_error)
}

export { SCHEME }
