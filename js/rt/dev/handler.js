import { env, stat } from '../io.js'

const as_false = () => false
const is_dir = (path) => stat(path).then((info) => info.is_dir === true).catch(as_false)

const absolute = (path) => (path.startsWith('/') ? path : `${env('PWD') ?? '.'}/${path}`)

const is_specifier = (value) => /^(rt|file|https?):/.test(value)

const encode_path = (path) => path.split('/').map(encodeURIComponent).join('/')

export const file_url = (path) =>
  /^(file|https?|rt):/.test(path) ? path : `file://${encode_path(absolute(path))}`

const dirname = (path) => {
  const cut = path.lastIndexOf('/')
  return cut <= 0 ? '/' : path.slice(0, cut)
}

export async function resolve_target(options = {}) {
  const candidate = options.entry == null || options.entry === '' ? null : String(options.entry)
  if (candidate !== null && is_specifier(candidate)) {
    return { root: options.root ?? env('PWD') ?? '.', entry: candidate }
  }
  if (candidate !== null && (await is_dir(candidate))) {
    return { root: options.root ?? candidate, entry: null }
  }
  if (candidate !== null) {
    const entry = absolute(candidate)
    return { root: options.root ?? dirname(entry), entry }
  }
  return { root: options.root ?? env('PWD') ?? '.', entry: null }
}

const choose = (module) => {
  if (typeof module.fetch === 'function') return module.fetch
  if (typeof module.default?.fetch === 'function') return module.default.fetch
  if (typeof module.default === 'function') return module.default
  return null
}

export const load_handler = async (entry) => {
  if (entry === null) return null
  const module = await import(file_url(entry))
  return choose(module)
}
