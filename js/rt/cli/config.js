import { chmod, env, mkdir, readFile, remove, stat, writeFile } from '../io.js'
import { configDir, stateDir } from '../paths.js'
import { createSecrets } from '../secrets.js'

const NODES = 'nodes.json'
const TOKENS = 'tokens.json'
const SECRETS = 'secrets.json'
const PROJECT = '.jsrex.json'
const PRIVATE_MASK = 0o077
const EXPIRY_MARGIN = 60_000

const CLOUD_SCOPES = {
  cloud: ['cloud:read', 'cloud:write', 'dns:write', 'certs:write', 'gate:write', 'gateway:write'],
  read: ['cloud:read'],
  dns: ['dns:write'],
  certs: ['certs:write'],
  gate: ['gate:write'],
}

const PROJECT_KEYS = new Set(['version', 'node', 'app', 'host', 'dir', 'entry', 'projects', 'serve'])
const SECRET_KEYS = new Set(['token', 'token_file', 'tokenFile', 'ssh', 'signing_key', 'url'])

const io_of = (options) => options.io ?? { chmod, env, mkdir, readFile, remove, stat, writeFile }
const the_error = (error) => error
const as_null = () => null
const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)
const text_of = (value) => (typeof value === 'string' ? value.trim() : '')
const mode_ok = (mode) => (Number(mode) & PRIVATE_MASK) === 0

const lookup_of = (io) => (key) => io.env(key)

const dirs_of = (io, options) => ({
  config: options.configDir ?? configDir(lookup_of(io)),
  state: options.stateDir ?? stateDir(lookup_of(io)),
  cwd: options.cwd ?? io.env('PWD') ?? '.',
})

export const paths = (options = {}) => {
  const io = io_of(options)
  const dirs = dirs_of(io, options)
  return {
    ...dirs,
    nodes: `${dirs.config}/${NODES}`,
    tokens: `${dirs.state}/${TOKENS}`,
    secrets: `${dirs.state}/${SECRETS}`,
    tokenDir: `${dirs.state}/tokens`,
    project: `${dirs.cwd}/${PROJECT}`,
  }
}

export const create_config = (options = {}) => {
  const io = io_of(options)
  const secrets = options.secrets ?? createSecrets()

  const load = async () => {
    const where = paths({ ...options, io })
    const nodes = await read_json(io, where.nodes, empty_nodes)
    if (nodes instanceof Error) return { ok: false, error: `nodes.json: ${nodes.message}` }
    const tokens = await read_json(io, where.tokens, empty_tokens)
    if (tokens instanceof Error) return { ok: false, error: `tokens.json: ${tokens.message}` }
    const project = await read_project(io, where.cwd)
    if (project instanceof Error) return { ok: false, error: project.message }
    return { ok: true, nodes, tokens, project: project ?? {}, paths: where }
  }

  const resolve_node = (flags, loaded, operation = 'deploy') => {
    if (text_of(flags.to) !== '') return direct_node(flags, operation)
    const name = flags.node ?? loaded.project?.node ?? loaded.nodes?.default
    const found = find_node(loaded.nodes, name)
    if (found === null) return unknown_node(name, loaded.nodes)
    return {
      ok: true,
      name: found.name,
      node: found.node,
      url: text_of(found.node.url).replace(/\/+$/, ''),
      root: flags.root ?? found.node[`${operation}_root`] ?? default_root(operation),
    }
  }

  const resolve_token = async (flags, loaded, node) => {
    const explicit = await explicit_token(io, flags)
    if (explicit !== null) return explicit
    const operation = flags.operation ?? 'deploy'
    const stored = await secret_token(secrets, node?.name, operation)
    if (stored !== null) return stored
    const record = await token_record(io, loaded.tokens, node?.name, operation)
    if (record !== null) return record
    return missing_token(node?.name, operation)
  }

  const save_nodes = (nodes) => write_json(io, paths({ ...options, io }).nodes, nodes, 0o644)
  const save_tokens = (tokens) => write_json(io, paths({ ...options, io }).tokens, tokens, 0o600)
  const token_path = (name, kind) => `${paths({ ...options, io }).tokenDir}/${safe_name(name)}.${safe_name(kind)}.token`

  return {
    load,
    resolve_node,
    resolve_token,
    save_nodes,
    save_tokens,
    token_path,
    secrets,
    paths: () => paths({ ...options, io }),
  }
}

export const parse_jwt = async (value) => {
  const parts = String(value ?? '').trim().split('.')
  if (parts.length !== 3) return null
  const payload = await decode_json(parts[1])
  if (!is_object(payload)) return null
  const scope = Array.isArray(payload.scope) ? payload.scope.map(String) : []
  const exp = Number.isFinite(Number(payload.exp)) ? Number(payload.exp) : null
  return { scope, exp, iss: payload.iss, aud: payload.aud }
}

export const scope_covers = (scope, operation) => {
  const list = Array.isArray(scope) ? scope : []
  if (list.includes('*')) return true
  if (operation === 'deploy' || operation === undefined) return true
  const wanted = CLOUD_SCOPES[operation] ?? []
  return wanted.some((value) => list.includes(value))
}

export const token_state = async (token, now = Date.now()) => {
  const claims = await parse_jwt(token)
  if (claims?.exp == null) return { claims, expired: false, expiresIn: null }
  const expiresIn = claims.exp * 1000 - now
  return { claims, expired: expiresIn <= EXPIRY_MARGIN, expiresIn }
}

export const sync_nodes = (local, graph) => {
  const nodes = { ...(local.nodes ?? {}) }
  for (const record of Array.isArray(graph) ? graph : []) {
    if (record?.kind !== 'node' || typeof record.name !== 'string') continue
    const existing = nodes[record.name] ?? {}
    nodes[record.name] = {
      ...existing,
      url: text_of(record.spec?.url) || existing.url,
      tags: Array.isArray(record.spec?.tags) ? record.spec.tags : existing.tags,
      addrs: record.spec?.addrs ?? existing.addrs,
      mesh: record.spec?.mesh ?? existing.mesh,
      dynamic: record.spec?.dynamic ?? existing.dynamic,
      rdns: record.spec?.rdns ?? existing.rdns,
      runtime: record.spec?.runtime ?? existing.runtime,
    }
  }
  return { ...local, nodes }
}

const empty_nodes = () => ({ version: 1, default: null, nodes: {} })
const empty_tokens = () => ({ version: 1, tokens: {} })
const default_root = (operation) => (operation === 'cloud' ? '/_cloud' : '/_deploy')
const safe_name = (value) => String(value ?? '').replace(/[^a-z0-9._-]/gi, '_')

const direct_node = (flags, operation) => ({
  ok: true,
  name: flags.node ?? null,
  node: null,
  url: text_of(flags.to).replace(/\/+$/, ''),
  root: flags.root ?? default_root(operation),
})

const find_node = (config, name) => {
  if (typeof name !== 'string' || name === '') return null
  const nodes = config?.nodes ?? {}
  if (nodes[name]) return { name, node: nodes[name] }
  for (const [key, node] of Object.entries(nodes)) {
    if (Array.isArray(node?.aliases) && node.aliases.includes(name)) return { name: key, node }
  }
  return null
}

const unknown_node = (name, config) => ({
  ok: false,
  code: 'unknown-node',
  message: name ? `unknown node ${JSON.stringify(name)}` : 'no node selected',
  nodes: Object.keys(config?.nodes ?? {}).sort(),
})

const read_json = async (io, path, fallback) => {
  const text = await io.readFile(path, { encoding: 'utf8' }).catch(as_null)
  if (text == null) return fallback()
  return Promise.resolve()
    .then(() => JSON.parse(text))
    .catch(the_error)
}

const write_json = async (io, path, value, mode) => {
  const dir = path.slice(0, path.lastIndexOf('/'))
  await io.mkdir(dir)
  await io.writeFile(path, JSON.stringify(value, null, 2) + '\n')
  await io.chmod(path, mode)
  return path
}

const read_project = async (io, cwd) => {
  let dir = String(cwd ?? '.').replace(/\/+$/, '') || '/'
  for (;;) {
    const file = `${dir}/${PROJECT}`
    const text = await io.readFile(file, { encoding: 'utf8' }).catch(as_null)
    if (text != null) return validate_project(file, text)
    const parent = dir.slice(0, dir.lastIndexOf('/')) || '/'
    if (parent === dir) return null
    dir = parent
  }
}

const validate_project = async (file, text) => {
  const parsed = await Promise.resolve().then(() => JSON.parse(text)).catch(the_error)
  return validate_project_value(file, parsed)
}

const validate_project_value = (file, parsed) => {
  if (parsed instanceof Error) return new Error(`${file} is not valid JSON`)
  if (!is_object(parsed)) return new Error(`${file} must contain an object`)
  for (const key of Object.keys(parsed)) {
    if (SECRET_KEYS.has(key)) return new Error(`${file} must not contain ${key}`)
    if (!PROJECT_KEYS.has(key)) return new Error(`${file} has unknown key ${key}`)
  }
  return parsed
}

const explicit_token = async (io, flags) => {
  const value = text_of(flags.token)
  if (value !== '') return { ok: true, token: value, source: 'flag', claims: await parse_jwt(value) }
  if (text_of(flags.tokenFile) !== '') return file_token(io, flags.tokenFile, 'flag')
  const name = text_of(flags.tokenEnv)
  if (name === '') return null
  const from_env = text_of(io.env(name))
  if (from_env === '') return null
  return { ok: true, token: from_env, source: `env:${name}`, claims: await parse_jwt(from_env) }
}

const secret_token = async (secrets, node, operation) => {
  if (typeof node !== 'string') return null
  const name = secret_name(node, operation)
  const value = await Promise.resolve().then(() => secrets.get(name)).catch(the_error)
  if (value instanceof Error) return { ok: false, code: 'secret', message: `secrets: ${value.message}`, node }
  if (typeof value !== 'string' || value === '') return null
  return checked_token(value, `secret:${name}`, operation, node)
}


const secret_name = (node, kind) => `node:${node}:${kind}`

const token_record = async (io, tokens, node, operation) => {
  if (typeof node !== 'string') return null
  const group = tokens?.tokens?.[node] ?? {}
  const direct = group[operation]
  const fallback = operation === 'deploy' ? null : group.deploy
  const chosen = direct ?? fallback
  if (!chosen) return null
  const result = await record_token(io, chosen, node, operation)
  if (result.ok || result.code !== 'scope') return result
  return null
}

const record_token = async (io, record, node, operation) => {
  if (typeof record.value === 'string' && record.value !== '') return checked_token(record.value, `node:${node}`, operation, node)
  if (typeof record.file === 'string' && record.file !== '') return file_token(io, record.file, `node:${node}`, operation, node)
  return { ok: false, code: 'token', message: `token record for ${node}/${operation} has no file or value` }
}

const file_token = async (io, path, source, operation = 'deploy', node = null) => {
  const info = await io.stat(path).catch(the_error)
  if (info instanceof Error) return { ok: false, code: 'missing', message: `token file ${path} is missing`, node }
  if (Number.isFinite(Number(info.mode)) && !mode_ok(info.mode)) {
    return { ok: false, code: 'mode', message: `token file ${path} must not be group/world readable`, node }
  }
  const value = text_of(await io.readFile(path, { encoding: 'utf8' }).catch(the_error))
  if (value === '') return { ok: false, code: 'missing', message: `token file ${path} is empty`, node }
  return checked_token(value, source, operation, node)
}

const checked_token = async (value, source, operation, node) => {
  const state = await token_state(value)
  if (state.expired) return { ok: false, code: 'expired', message: `token for ${node ?? 'node'} is expired`, node }
  if (!scope_covers(state.claims?.scope, operation)) {
    return { ok: false, code: 'scope', message: `token for ${node ?? 'node'} does not cover ${operation}`, node }
  }
  return { ok: true, token: value, source, claims: state.claims, expiresIn: state.expiresIn, node }
}

const missing_token = (node, operation) => ({
  ok: false,
  code: 'missing',
  message: node ? `no ${operation} token for ${node}` : `no ${operation} token`,
  node,
})

const decode_json = (text) => {
  const padded = String(text).replace(/-/g, '+').replace(/_/g, '/')
  const full = padded + '='.repeat((4 - (padded.length % 4)) % 4)
  const bytes = Uint8Array.from(atob(full), (char) => char.charCodeAt(0))
  return Promise.resolve()
    .then(() => JSON.parse(new TextDecoder().decode(bytes)))
    .catch(as_null)
}
