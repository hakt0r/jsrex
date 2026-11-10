import { env, readFile } from '../io.js'

const PROJECT = '.jsrex.json'
const KEYS = new Set([
  'entry',
  'root',
  'host',
  'port',
  'https',
  'trust',
  'untrust',
  'renew',
  'tls',
  'acme',
  'watch',
  'tlsDir',
])
const the_error = (error) => error
const as_null = () => null

const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return text instanceof Error ? text : new Error('invalid JSON')
  }
}

const absolute = (path, cwd) => (path.startsWith('/') ? path : `${cwd}/${path}`)

const nearest = async (io, start, cwd) => {
  let dir = absolute(start, cwd).replace(/\/+$/, '') || '/'
  for (;;) {
    const path = `${dir}/${PROJECT}`
    const text = await io.readFile(path, { encoding: 'utf8' }).catch(as_null)
    if (text != null) return { path, value: parse(text) }
    const parent = dir.slice(0, dir.lastIndexOf('/')) || '/'
    if (parent === dir) return null
    dir = parent
  }
}

const file_section = (value) => (is_object(value?.serve) ? value.serve : null)
const explicit_section = (value) => (is_object(value.serve) ? value.serve : value)

const clean = (path) => {
  const absolute = path.startsWith('/')
  const parts = []
  for (const part of path.split('/')) {
    if (part === '' || part === '.') continue
    if (part === '..') parts.pop()
    else parts.push(part)
  }
  return `${absolute ? '/' : ''}${parts.join('/')}`
}

const join = (base, path) => {
  if (path == null || path === '') return path
  return clean(path.startsWith('/') ? path : `${base}/${path}`)
}

const hook = (base, value) =>
  Array.isArray(value) ? value.map((part, index) => (index === 0 ? join(base, part) : part)) : join(base, value)

const resolve_paths = (config, base) => ({
  ...config,
  root: join(base, config.root),
  entry: join(base, config.entry),
  tlsDir: join(base, config.tlsDir),
  acme: is_object(config.acme)
    ? { ...config.acme, dir: join(base, config.acme.dir), hook: hook(base, config.acme.hook) }
    : config.acme,
})

const validate = (config, file) => {
  if (!is_object(config)) return new Error(`${file}: serve must be an object`)
  for (const key of Object.keys(config)) {
    if (!KEYS.has(key)) return new Error(`${file}: unknown serve key ${key}`)
  }
  return config
}

const merge = (config, options) => {
  const merged = { ...config }
  for (const [key, value] of Object.entries(options)) {
    if (value !== undefined) merged[key] = value
  }
  for (const key of ['tls', 'acme']) {
    if (is_object(config[key]) && is_object(options[key])) merged[key] = { ...config[key], ...options[key] }
  }
  return merged
}

export async function load_serve_config(options = {}, io = { env, readFile }) {
  if (options.config === false) return options
  if (is_object(options.config)) return merge(explicit_section(options.config), options)
  const cwd = io.env('PWD') ?? '.'
  const found = options.config
    ? {
        path: absolute(String(options.config), cwd),
        value: parse(await io.readFile(absolute(String(options.config), cwd), { encoding: 'utf8' }).catch(the_error)),
      }
    : await nearest(io, options.root ?? cwd, cwd)
  if (found === null) return options
  if (found.value instanceof Error) throw new Error(`${found.path}: ${found.value.message}`)
  const raw = file_section(found.value)
  if (raw == null) return options
  const config = validate(raw, found.path)
  if (config instanceof Error) throw config
  const base = found.path.slice(0, found.path.lastIndexOf('/')) || '/'
  return merge(resolve_paths(config, base), options)
}
