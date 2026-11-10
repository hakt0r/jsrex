import { BundleError } from './bundle.js'

const IMPORT_MAP_FILE = 'importmap.json'
const IMPORT_MAP_KEYS = new Set(['imports'])
const URL_SCHEME = /^[A-Za-z][A-Za-z0-9+.-]*:/
const the_error = (error) => error

export async function validateImportMap(files) {
  const file = files.find((entry) => entry.path === IMPORT_MAP_FILE)
  if (file === undefined) return
  const text = new TextDecoder().decode(file.bytes)
  const map = await Promise.resolve().then(() => JSON.parse(text)).catch(the_error)
  if (map instanceof Error) fail('must be valid JSON')
  if (!is_record(map)) fail('must be a JSON object')
  for (const key of Object.keys(map)) {
    if (!IMPORT_MAP_KEYS.has(key)) fail('key `' + key + '` is not supported')
  }
  if (!is_record(map.imports)) fail('`imports` must be an object')
  const paths = new Set(files.map((entry) => entry.path))
  for (const [specifier, target] of Object.entries(map.imports)) {
    validate_entry(specifier, target, paths)
  }
}

const fail = (message) => {
  throw new BundleError('import map: ' + message)
}

const validate_entry = (specifier, target, paths) => {
  const prefix = specifier.endsWith('/')
  if (!is_bare_specifier(specifier)) fail('key `' + specifier + '` must be a bare specifier')
  if (typeof target !== 'string' || target === '') fail('entry `' + specifier + '` needs a target')
  if (URL_SCHEME.test(target) || target.startsWith('//')) {
    fail('entry `' + specifier + '` must be a bundle-relative path, got `' + target + '`')
  }
  if (prefix && !target.endsWith('/')) fail('entry `' + specifier + '` is a prefix and must map to a directory')
  const path = bundle_path(specifier, target, prefix)
  const found = prefix ? [...paths].some((candidate) => candidate.startsWith(path + '/')) : paths.has(path)
  if (!found) fail('entry `' + specifier + '` points at missing file `' + path + '`')
}

const is_bare_specifier = (specifier) =>
  specifier !== '' &&
  !URL_SCHEME.test(specifier) &&
  !specifier.startsWith('/') &&
  !specifier.startsWith('./') &&
  !specifier.startsWith('../')

const bundle_path = (specifier, target, prefix) => {
  const text = target.startsWith('./') ? target.slice(2) : target
  const path = prefix ? text.replace(/\/+$/, '') : text
  const segments = path.split('/')
  if (segments.some((segment) => segment === '' || segment === '.' || segment === '..')) {
    fail('entry `' + specifier + '` must stay inside the bundle')
  }
  return path
}

const is_record = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)
