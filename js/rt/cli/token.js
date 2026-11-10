import { Command } from '../process.js'
import { create_config } from './config.js'
import * as TOKENS from './tokens.js'

const the_error = (error) => error

const default_run = async (spec) => {
  const command = new Command('ssh', {
    args: spec.args,
    stdin: 'null',
    stdout: { encoding: 'utf-8' },
    stderr: { encoding: 'utf-8' },
  })
  const result = await command.output().catch(the_error)
  if (result instanceof Error) return { code: null, success: false, stdout: '', stderr: result.message }
  return result
}

export const run = async (options, deps = {}) => {
  const out = deps.print ?? ((line) => console.log(line))
  const config = create_config({ io: deps.io, secrets: deps.secrets })
  const loaded = await config.load()
  if (!loaded.ok) return fail(out, loaded.error)
  const context = {
    options,
    deps,
    config,
    loaded,
    out,
    now: deps.now ?? Date.now(),
    runner: deps.run ?? default_run,
  }
  if (options.verb === 'mint') return mint(context)
  if (options.verb === 'list') return list(context)
  if (options.verb === 'refresh') return refresh(context)
  if (options.verb === 'rm') return remove(context)
  if (options.verb === 'path') return path(context)
  return fail(out, `unknown verb ${options.verb}`)
}

const mint = async (context, choices = null) => {
  const node = await resolve(context)
  if (!node.ok) return fail(context.out, node.error)
  const scope = choices ?? TOKENS.resolve_scope(context.options)
  if (!scope.ok) return fail(context.out, scope.error)
  if (typeof node.node?.ssh !== 'string' || node.node.ssh === '') return fail(context.out, ssh_missing(node.name))
  const minted = await TOKENS.mint({
    ssh: node.node.ssh,
    remote_jsrex: node.node.remote_jsrex,
    signing_key: node.node.signing_key,
    scope: scope.scope,
    ttl: context.options.ttl,
    run: context.runner,
    now: context.now,
  })
  if (!minted.ok) return fail(context.out, minted.error)
  const stored = await store(context, node.name, choices?.kind ?? kind_of(context.options) ?? scope.kind, minted)
  return stored.ok ? print_minted(context, stored) : fail(context.out, stored.error)
}

const list = async (context) => {
  const node = await selected(context)
  if (node instanceof Error) return fail(context.out, node.message)
  const rows = TOKENS.list_tokens(context.loaded.tokens, node, context.now)
  if (context.options.json === true) context.out(JSON.stringify(rows, null, 2))
  else for (const row of rows) context.out(line_of(row))
  return { ok: true, rows }
}

const refresh = async (context) => {
  const node = await resolve(context)
  if (!node.ok) return fail(context.out, node.error)
  const kind = require_kind(context.options)
  if (kind instanceof Error) return fail(context.out, kind.message)
  const record = TOKENS.record_for(context.loaded.tokens, node.name, kind)
  if (record === null) return fail(context.out, `no ${kind} token for ${node.name}`)
  const scope = TOKENS.parse_scope(context.options.scope)
  const chosen = scope.length > 0 ? scope : TOKENS.read_scope(record)
  if (chosen.length === 0) return fail(context.out, `token ${node.name}/${kind} has no scope; pass --scope`)
  return mint(context, { ok: true, kind, scope: chosen })
}

const remove = async (context) => {
  const node = await resolve(context)
  if (!node.ok) return fail(context.out, node.error)
  const kind = require_kind(context.options)
  if (kind instanceof Error) return fail(context.out, kind.message)
  const record = TOKENS.record_for(context.loaded.tokens, node.name, kind)
  const file = record?.file ?? context.config.token_path(node.name, kind)
  const tokens = TOKENS.remove_token(context.loaded.tokens, node.name, kind)
  const saved = await context.config.save_tokens(tokens).catch(the_error)
  if (saved instanceof Error) return fail(context.out, saved.message)
  const removed = await remove_value(context, node.name, kind, record, file)
  if (removed instanceof Error) return fail(context.out, removed.message)
  context.out(`removed ${node.name}/${kind}`)
  return { ok: true, node: node.name, kind, file }
}

const path = async (context) => {
  const node = await resolve(context)
  if (!node.ok) return fail(context.out, node.error)
  const kind = require_kind(context.options)
  if (kind instanceof Error) return fail(context.out, kind.message)
  const record = TOKENS.record_for(context.loaded.tokens, node.name, kind)
  const file = record?.secret ? context.config.paths().secrets : record?.file ?? context.config.token_path(node.name, kind)
  context.out(file)
  return { ok: true, node: node.name, kind, path: file }
}

const store = async (context, node, kind, minted) => {
  const secret = TOKENS.secret_name(node, kind)
  const written = await Promise.resolve().then(() => context.config.secrets.set(secret, minted.token)).catch(the_error)
  if (written instanceof Error) return { ok: false, error: written.message }
  const record = {
    secret,
    scope: minted.claims.scope,
    exp: minted.claims.exp,
    minted: new Date(context.now).toISOString(),
    via: 'ssh',
  }
  const tokens = TOKENS.record_token(context.loaded.tokens, node, kind, record)
  const saved = await context.config.save_tokens(tokens).catch(the_error)
  if (saved instanceof Error) return { ok: false, error: saved.message }
  context.loaded.tokens = tokens
  return {
    ok: true,
    node,
    kind,
    scope: record.scope,
    exp: record.exp,
    secret,
    file: context.config.paths().secrets,
  }
}

const remove_value = async (context, node, kind, record, file) => {
  if (record?.secret) {
    const removed = await Promise.resolve().then(() => context.config.secrets.remove(record.secret)).catch(the_error)
    return removed instanceof Error ? removed : null
  }
  await TOKENS.remove_file({ io: context.deps.io, path: file })
  return null
}

const print_minted = (context, stored) => {
  const expiresAt = new Date(stored.exp * 1000).toISOString()
  const row = {
    node: stored.node,
    kind: stored.kind,
    scope: stored.scope,
    exp: stored.exp,
    expiresAt,
    secret: stored.secret,
    file: stored.file,
  }
  if (context.options.json === true) context.out(JSON.stringify(row, null, 2))
  else context.out(`${row.node}/${row.kind} scope=${row.scope.join(',')} exp=${row.expiresAt} ${row.secret}`)
  return { ok: true, ...row }
}

const resolve = async (context) => {
  const name = context.options.node
  if (typeof name !== 'string' || name === '') return { ok: false, error: 'token needs a node' }
  const node = context.config.resolve_node({ node: name }, context.loaded)
  if (!node.ok) return { ok: false, error: `${node.message}: ${node.nodes.join(', ')}` }
  return { ok: true, name: node.name, node: node.node }
}

const selected = async (context) => {
  const name = context.options.node
  if (typeof name !== 'string' || name === '') return null
  const node = await resolve(context)
  return node.ok ? node.name : new Error(node.error)
}

const kind_of = (options) => {
  const kind = typeof options.kind === 'string' ? options.kind.trim() : ''
  return kind === '' ? null : kind
}

const require_kind = (options) => {
  const kind = kind_of(options)
  return kind === null ? new Error('token needs --kind') : kind
}

const ssh_missing = (node) => `node ${node} has no ssh; set it with jsrex node add or pass --token-file`

const line_of = (row) => `${row.node}/${row.kind} ${row.scope.join(',')} ${row.expiresIn ?? '?'}s ${row.source} ${row.file ?? ''}`

const fail = (out, error) => {
  out(`token: ${error}`)
  return { ok: false, error }
}

const options = globalThis.__jsrexToken
if (options) {
  const result = await run(options)
  if (!result.ok) throw new Error(result.error)
}
