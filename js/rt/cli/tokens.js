import { parse_jwt } from './config.js'
import { chmod, mkdir, remove, writeFile } from '../io.js'

export const PRESETS = Object.freeze({
  deploy: ['*'],
  cloud: ['cloud:read', 'cloud:write', 'dns:write', 'certs:write', 'gate:write', 'gateway:write'],
  ops: ['cloud:read', 'cloud:write', 'dns:write', 'certs:write', 'gate:write', 'gateway:write'],
  read: ['cloud:read'],
  dns: ['dns:write'],
  certs: ['certs:write'],
  gate: ['gate:write'],
  gateway: ['gateway:write'],
})

const DEFAULT_TTL = 86400
const DEFAULT_REMOTE = '/var/www/jsrex/bin/jsrex'
const DEFAULT_KEY = '/etc/jsrex/deploy-key.json'

const SSH_PATTERN = /^[A-Za-z0-9._-]+(@[A-Za-z0-9._-]+)?$/
const SCOPE_PATTERN = /^[A-Za-z0-9._*:-]+$/
const UNSAFE_PATH = /[\s'"`\\]/
const EXPIRY_MARGIN = 60_000
const FILE_IO = { chmod, mkdir, remove, writeFile }

const the_error = (error) => error
const text_of = (value) => (typeof value === 'string' ? value.trim() : '')

export const preset_scope = (name, hosts = []) => {
  const base = PRESETS[name]
  if (base === undefined) return null
  if (name === 'deploy' && hosts.length > 0) return [...hosts]
  return [...base]
}

export const parse_scope = (value) => text_of(value).split(',').map(text_of).filter(Boolean)

export const resolve_scope = ({ preset = null, scope = null, hosts = null } = {}) => {
  const explicit = parse_scope(scope)
  const named = parse_scope(hosts)
  if (preset !== null && explicit.length > 0) return { ok: false, error: 'use either --preset or --scope, not both' }
  const values = preset !== null ? preset_scope(preset, named) : explicit
  if (values === null) return { ok: false, error: `unknown preset ${preset}` }
  if (values.length === 0) return { ok: false, error: 'mint needs --preset or --scope' }
  const invalid = values.find((value) => !SCOPE_PATTERN.test(value))
  if (invalid !== undefined) return { ok: false, error: `invalid scope ${JSON.stringify(invalid)}` }
  return { ok: true, kind: preset ?? 'deploy', scope: values }
}

export const validate_ssh = (value) => {
  const text = typeof value === 'string' ? value : ''
  return SSH_PATTERN.test(text) ? text : new Error(`invalid ssh target ${JSON.stringify(text)}`)
}

export const validate_path = (value) => {
  const text = typeof value === 'string' ? value : ''
  if (!text.startsWith('/') || UNSAFE_PATH.test(text)) return new Error(`unsafe remote path ${JSON.stringify(text)}`)
  return text
}

export const remote_command = (options = {}) => {
  const remote = validate_path(options.remote_jsrex ?? DEFAULT_REMOTE)
  if (remote instanceof Error) return remote
  const key = validate_path(options.signing_key ?? DEFAULT_KEY)
  if (key instanceof Error) return key
  const ttl = validate_ttl(options.ttl)
  if (ttl instanceof Error) return ttl
  const scope = validate_scopes(options.scope)
  if (scope instanceof Error) return scope
  return `${remote} deploy token --key '${key}' --scope '${scope.join(',')}' --ttl ${ttl}`
}

export const ssh_argv = (options = {}) => {
  const ssh = validate_ssh(options.ssh)
  if (ssh instanceof Error) return ssh
  const remote = remote_command(options)
  if (remote instanceof Error) return remote
  return { ssh, remote, args: ['-o', 'BatchMode=yes', ssh, remote] }
}

export const mint = async (options = {}) => {
  const plan = ssh_argv(options)
  if (plan instanceof Error) return { ok: false, error: plan.message }
  const run = options.run ?? unavailable
  const reply = await run({ program: 'ssh', args: plan.args, ssh: plan.ssh, remote: plan.remote }).catch(the_error)
  if (reply instanceof Error) return { ok: false, error: reply.message }
  if (reply.success === false || (reply.code ?? 0) !== 0) return { ok: false, error: error_text(reply) }
  return verify_token(text_of(reply.stdout), options.scope, options.now)
}

export const verify_token = async (token, scope, now = Date.now()) => {
  const claims = await parse_jwt(token)
  if (claims === null) return { ok: false, error: 'ssh mint returned an invalid token' }
  if (claims.exp == null) return { ok: false, error: 'token has no exp' }
  if (claims.exp * 1000 - now <= EXPIRY_MARGIN) return { ok: false, error: 'token is already expired' }
  const wanted = Array.isArray(scope) ? scope : []
  if (!covers(claims.scope, wanted)) return { ok: false, error: `token does not cover ${wanted.join(',')}` }
  return { ok: true, token, claims }
}

export const covers = (scope, wanted) => {
  const list = Array.isArray(scope) ? scope : []
  if (list.includes('*')) return true
  return wanted.every((value) => list.includes(value))
}

export const write_token = async ({ io, path, token }) => {
  const target = io ?? FILE_IO
  const dir = path.slice(0, path.lastIndexOf('/'))
  const made = await target.mkdir(dir).catch(the_error)
  if (made instanceof Error) return made
  const wrote = await target.writeFile(path, token + '\n').catch(the_error)
  if (wrote instanceof Error) return wrote
  const mode = await target.chmod(path, 0o600).catch(the_error)
  return mode instanceof Error ? mode : path
}

export const remove_file = async ({ io, path }) => {
  await (io ?? FILE_IO).remove(path).catch(the_error)
  return path
}

export const secret_name = (node, kind) => `node:${node}:${kind}`

export const record_for = (tokens, node, kind) => tokens?.tokens?.[node]?.[kind] ?? null

export const read_scope = (record) => {
  const scope = Array.isArray(record?.scope) ? record.scope : []
  return scope.map(String)
}

export const record_token = (tokens, node, kind, record) => {
  const groups = { ...(tokens?.tokens ?? {}) }
  groups[node] = { ...(groups[node] ?? {}), [kind]: record }
  return { ...(tokens ?? {}), version: tokens?.version ?? 1, tokens: groups }
}

export const remove_token = (tokens, node, kind) => {
  const groups = { ...(tokens?.tokens ?? {}) }
  const kinds = { ...(groups[node] ?? {}) }
  delete kinds[kind]
  if (Object.keys(kinds).length > 0) groups[node] = kinds
  else delete groups[node]
  return { ...(tokens ?? {}), version: tokens?.version ?? 1, tokens: groups }
}

export const list_tokens = (tokens, node = null, now = Date.now()) => {
  const groups = tokens?.tokens ?? {}
  return Object.entries(groups)
    .filter(([name]) => node === null || name === node)
    .flatMap(([name, kinds]) => Object.entries(kinds ?? {}).map(([kind, record]) => row_of(name, kind, record, now)))
}

const validate_ttl = (value) => {
  const ttl = Number(value ?? DEFAULT_TTL)
  if (Number.isInteger(ttl) && ttl > 0) return ttl
  return new Error(`ttl must be a positive integer, got ${JSON.stringify(value)}`)
}

const validate_scopes = (scope) => {
  const values = Array.isArray(scope) ? scope.map(text_of).filter(Boolean) : []
  if (values.length === 0) return new Error('scope is empty')
  const invalid = values.find((value) => !SCOPE_PATTERN.test(value))
  return invalid === undefined ? values : new Error(`invalid scope ${JSON.stringify(invalid)}`)
}

const error_text = (reply) => text_of(reply.stderr) || `ssh exited ${reply.code ?? 'unknown'}`

const row_of = (node, kind, record, now) => ({
  node,
  kind,
  scope: Array.isArray(record?.scope) ? record.scope : [],
  exp: record?.exp ?? null,
  expiresIn: expires_in(record?.exp, now),
  file: record?.file ?? null,
  secret: record?.secret ?? null,
  source: record?.via ?? source_of(record),
})

const source_of = (record) => {
  if (typeof record?.secret === 'string') return 'store'
  return typeof record?.value === 'string' ? 'inline' : 'file'
}

const expires_in = (exp, now) => {
  if (exp == null || !Number.isFinite(Number(exp))) return null
  return Math.max(0, Math.floor((Number(exp) * 1000 - now) / 1000))
}

const unavailable = () => Promise.reject(new Error('ssh runner is not configured'))
