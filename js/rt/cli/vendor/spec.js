import { readFile } from '../../io.js'
import { join } from './paths.js'

const SCHEME = /^([a-z][a-z0-9+.-]*):/i
const SAFE_SEGMENT = /^[A-Za-z0-9._~!$&'()*+,;=:@-]+$/
const SAFE_VERSION = /^[A-Za-z0-9.^~<>=*+_-]+$/
const DEFAULTS = {
  npm: 'https://esm.sh/{name}{at}{version}{subpath}',
  jsr: 'https://esm.sh/jsr/{name}{at}{version}{subpath}',
}
const CONFIG_FILE = 'jsrex.json'

const the_error = (error) => error
const as_missing = () => null

export const parse_spec = (spec, alias) => {
  const scheme = SCHEME.exec(spec)
  if (scheme !== null && /^https?$/i.test(scheme[1])) return direct_spec(spec, alias)
  const protocol = scheme === null ? 'npm' : scheme[1].toLowerCase()
  const rest = scheme === null ? spec : spec.slice(scheme[0].length)
  const parsed = parse_package(rest)
  return { protocol, ...parsed, key: alias ?? parsed.key }
}

export const load_registries = async (dir, overrides) => {
  const configured = await read_config(dir)
  return { ...DEFAULTS, ...configured, ...parse_overrides(overrides) }
}

export const registry_url = (spec, registries) => {
  if (spec.direct) return spec.url
  const template = registries[spec.protocol]
  if (typeof template !== 'string' || template === '') {
    throw new Error(
      'vendor: unknown protocol `' + spec.protocol + ':`; add `--registry ' + spec.protocol + '=URL`',
    )
  }
  return tidy(fill(template, spec))
}

const direct_spec = (url, alias) => {
  const key = alias ?? key_from_url(url)
  return { protocol: SCHEME.exec(url)[1].toLowerCase(), direct: true, url, name: key, version: '', subpath: '', key }
}

const parse_package = (rest) => {
  if (rest === '') throw new Error('vendor: missing package name')
  const path_start = rest.startsWith('@') ? rest.indexOf('/') + 1 : 0
  if (rest.startsWith('@') && path_start === 0) throw new Error('vendor: scoped packages need `@scope/name`')
  const slash = rest.indexOf('/', path_start)
  const head = slash < 0 ? rest : rest.slice(0, slash)
  const tail = slash < 0 ? '' : rest.slice(slash + 1)
  const { name, version, subpath } = split_version(rest, head, tail)
  validate({ name, version, subpath })
  return { name, version, subpath, key: subpath === '' ? name : name + '/' + subpath }
}

const split_version = (rest, head, tail) => {
  const head_at = head.indexOf('@', rest.startsWith('@') ? 1 : 0)
  if (head_at > 0) return { name: head.slice(0, head_at), version: head.slice(head_at + 1), subpath: tail }
  const tail_at = tail.lastIndexOf('@')
  if (tail_at >= 0) return { name: head, version: tail.slice(tail_at + 1), subpath: tail.slice(0, tail_at) }
  return { name: head, version: '', subpath: tail }
}

const validate = ({ name, version, subpath }) => {
  if (!is_safe_path(name)) throw new Error('vendor: invalid package name `' + name + '`')
  if (version !== '' && !SAFE_VERSION.test(version)) throw new Error('vendor: invalid version `' + version + '`')
  if (subpath !== '' && !is_safe_path(subpath)) throw new Error('vendor: invalid subpath `' + subpath + '`')
}

const is_safe_path = (value) =>
  value.split('/').every((part) => part !== '' && part !== '.' && part !== '..' && SAFE_SEGMENT.test(part))

const fill = (template, spec) => {
  const vars = {
    name: spec.name,
    version: spec.version,
    subpath: spec.subpath === '' ? '' : '/' + spec.subpath,
    at: spec.version === '' ? '' : '@',
    key: spec.key,
    spec: spec.key,
  }
  return template.replace(/\{([a-z]+)\}/g, (whole, name) => vars[name] ?? whole)
}

const tidy = (url) =>
  url
    .replace(/([^:])\/{2,}/g, (whole, lead) => lead + '/')
    .replace(/\/+$/, '')

const read_config = async (dir) => {
  const text = await readFile(join(dir, CONFIG_FILE), { encoding: 'utf8' }).catch(as_missing)
  if (text === null) return {}
  const value = await Promise.resolve().then(() => JSON.parse(text)).catch(the_error)
  if (value instanceof Error) throw new Error('vendor: ' + CONFIG_FILE + ' is not valid JSON')
  return normalize(value?.registries ?? {})
}

const normalize = (registries) => {
  if (registries === null || typeof registries !== 'object') return {}
  const out = {}
  for (const [name, value] of Object.entries(registries)) {
    const url = typeof value === 'string' ? value : value?.url
    if (typeof url === 'string' && url !== '') out[name.toLowerCase()] = url
  }
  return out
}

const parse_overrides = (overrides) => {
  const out = {}
  for (const entry of overrides ?? []) {
    const [name, ...rest] = entry.split('=')
    const url = rest.join('=')
    if (name !== '' && url !== '') out[name.toLowerCase()] = url
  }
  return out
}

const key_from_url = (url) => {
  const parsed = new URL(url)
  const segments = parsed.pathname.split('/').filter((part) => part !== '')
  const last = segments.pop() ?? parsed.host
  return last.replace(/\.[a-z0-9]+$/i, '').replace(/@[^@/]*$/, '') || parsed.host
}

