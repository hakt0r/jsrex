import { chmod, env, mkdir, readFile, remove, stat, writeFile } from '../io.js'
import { fetch as rt_fetch } from '../http.js'
import { create_config, sync_nodes } from './config.js'
import { add_node, diff_nodes, node_row, project_record, remove_node, rename_node, rows_of } from './nodes.js'

export {
  add_node,
  canonical_name,
  diff_nodes,
  name_of,
  node_row,
  normalize_url,
  project_record,
  remove_node,
  rename_node,
  rows_of,
  token_expiry,
} from './nodes.js'

const DEFAULT_CLOUD_ROOT = '/_cloud'
const TIMEOUT_MS = 2_000
const MESH_TLS_PORT = 443
const PROJECT = '.jsrex.json'

const the_error = (error) => error
const as_false = () => false
const as_true = () => true
const as_empty = () => ''
const noop = () => {}
const print_json = (value) => console.log(JSON.stringify(value, null, 2))

const io_of = (options) => options.io ?? { chmod, env, mkdir, readFile, remove, stat, writeFile }
const fetch_of = (options) => options.fetch ?? rt_fetch

export const run = async (options) => {
  const io = io_of(options)
  const config = create_config({ ...options, io })
  const verb = options.verb
  if (verb === 'add') return run_add(config, options)
  if (verb === 'list') return run_list(config, options)
  if (verb === 'show') return run_show(config, options)
  if (verb === 'use') return run_use(config, options, io)
  if (verb === 'test') return run_test(config, options)
  if (verb === 'sync') return run_sync(config, options)
  if (verb === 'apply') return run_apply(config, options)
  if (verb === 'rename') return run_rename(config, options)
  if (verb === 'rm') return run_rm(config, options, io)
  throw new Error('node: unknown verb ' + verb)
}

const load_or_fail = async (config) => {
  const loaded = await config.load()
  if (!loaded.ok) throw new Error('node: ' + loaded.error)
  return loaded
}

const resolve_or_fail = (config, loaded, name) => {
  const node = config.resolve_node({ node: name }, loaded, 'cloud')
  if (node.ok) return node
  const known = Array.isArray(node.nodes) && node.nodes.length > 0 ? ' (' + node.nodes.join(', ') + ')' : ''
  throw new Error('node: ' + node.message + known)
}

const run_add = async (config, options) => {
  const loaded = await load_or_fail(config)
  const result = add_node(loaded, options)
  if (!result.ok) throw new Error('node: ' + result.message)
  await config.save_nodes(result.nodes)
  console.log('added ' + result.name + (result.nodes.default === result.name ? ' (default)' : ''))
}

const run_list = async (config, options) => {
  const loaded = await load_or_fail(config)
  const rows = rows_of(loaded)
  if (options.json) return print_json({ default: loaded.nodes.default ?? null, nodes: rows })
  print_rows(rows)
}

const run_show = async (config, options) => {
  const loaded = await load_or_fail(config)
  const node = resolve_or_fail(config, loaded, options.name)
  const row = { ...node_row(node.name, node.node, loaded.tokens), default: loaded.nodes.default === node.name }
  if (options.json) return print_json(row)
  console.log(line_of(row))
}

const run_use = async (config, options, io) => {
  const loaded = await load_or_fail(config)
  const node = resolve_or_fail(config, loaded, options.name)
  if (options.local) return write_project(io, config, node.name)
  await config.save_nodes({ ...loaded.nodes, default: node.name })
  console.log('default node: ' + node.name)
}

const run_rename = async (config, options) => {
  const loaded = await load_or_fail(config)
  const result = rename_node(loaded, options.name, options.operands?.[0])
  if (!result.ok) throw new Error('node: ' + result.message)
  await copy_secrets(config, result.moved)
  await config.save_tokens(result.tokens)
  await config.save_nodes(result.nodes)
  await drop_secrets(config, result.moved)
  console.log('renamed ' + result.old + ' -> ' + result.name)
}

const run_rm = async (config, options, io) => {
  const loaded = await load_or_fail(config)
  const result = remove_node(loaded, options.name, {
    purge: options.purge === true,
    force: options.force === true,
    tokenPath: config.token_path,
  })
  if (!result.ok) throw new Error('node: ' + result.message)
  for (const file of result.files) await io.remove(file).catch(noop)
  await config.save_tokens(result.tokens)
  await config.save_nodes(result.nodes)
  for (const secret of result.secrets) await attempt(() => config.secrets.remove(secret)).catch(noop)
  console.log('removed ' + result.name + (options.purge ? ' (tokens purged)' : ''))
}

const copy_secrets = async (config, moved) => {
  for (const { from, to } of moved ?? []) {
    const value = await attempt(() => config.secrets.get(from))
    if (value instanceof Error) throw new Error('node: ' + value.message)
    if (value != null) await attempt(() => config.secrets.set(to, value)).then(raise)
  }
}

const drop_secrets = async (config, moved) => {
  for (const { from } of moved ?? []) await attempt(() => config.secrets.remove(from)).catch(noop)
}

const attempt = (fn) => Promise.resolve().then(fn).catch(the_error)

const raise = (value) => {
  if (value instanceof Error) throw new Error('node: ' + value.message)
  return value
}

const run_test = async (config, options) => {
  const loaded = await load_or_fail(config)
  const node = resolve_or_fail(config, loaded, options.name)
  const health = await health_of(options, node)
  const auth = await auth_of(config, options, loaded, node)
  if (options.json) print_json({ node: node.name, health, auth })
  else print_test(node.name, health, auth)
  if (!health.ok || !auth.ok) throw new Error('node: test failed for ' + node.name)
}

const run_sync = async (config, options) => {
  const loaded = await load_or_fail(config)
  const node = resolve_or_fail(config, loaded, options.name)
  const token = await config.resolve_token({ operation: 'cloud' }, loaded, node)
  if (!token.ok) throw new Error('node: ' + token.message)
  const graph = await fetch_graph(options, node, token.token)
  const next = sync_nodes(loaded.nodes, graph.records)
  const diff = diff_nodes(loaded.nodes, next)
  if (!options.dryRun) await config.save_nodes(next)
  report_sync(diff, options, options.dryRun === true)
}

const run_apply = async (config, options) => {
  const loaded = await load_or_fail(config)
  const node = resolve_or_fail(config, loaded, options.name)
  const token = await config.resolve_token({ operation: 'cloud' }, loaded, node)
  if (!token.ok) throw new Error('node: ' + token.message)
  const records = apply_records(loaded)
  if (options.dryRun) return report_apply(records, options, true)
  for (const record of records) await send_apply(options, node, token.token, record)
  report_apply(records, options, false)
}

const health_of = async (options, node) => {
  const init = { ...probe_init(node), signal: timeout_signal(TIMEOUT_MS) }
  const response = await fetch_of(options)(node.url + '/_health', init).catch(the_error)
  if (response instanceof Error) return { ok: false, status: null, error: response.message }
  return { ok: response.ok, status: response.status }
}

const auth_of = async (config, options, loaded, node) => {
  const token = await config.resolve_token({ operation: 'cloud' }, loaded, node)
  if (!token.ok) return { ok: false, status: null, source: null, expiresIn: null, reason: token.code }
  const response = await fetch_of(options)(cloud_graph_url(node), { headers: auth_headers(token.token) }).catch(the_error)
  if (response instanceof Error) {
    return { ok: false, status: null, source: token.source, expiresIn: token.expiresIn ?? null, reason: 'network' }
  }
  const reason = auth_reason(response.status)
  return {
    ok: response.status === 200 || response.status === 404,
    status: response.status,
    source: token.source,
    expiresIn: token.expiresIn ?? null,
    reason,
  }
}

const fetch_graph = async (options, node, token) => {
  const response = await fetch_of(options)(cloud_graph_url(node), { headers: auth_headers(token) })
  if (!response.ok) throw new Error('node: graph ' + response.status + ' ' + (await response.text().catch(as_empty)))
  const body = await response.json().catch(the_error)
  if (body instanceof Error) throw new Error('node: graph response is not JSON')
  return body
}

const apply_records = (loaded) =>
  Object.entries(loaded.nodes?.nodes ?? {})
    .filter(([, record]) => typeof record?.url === 'string')
    .map(([name, record]) => ({ name, spec: node_spec(record) }))

const node_spec = (record) => ({
  url: record.url,
  ...(Array.isArray(record.tags) ? { tags: record.tags } : {}),
  ...(is_object(record.addrs) ? { addrs: record.addrs } : {}),
  ...(is_object(record.mesh) ? { mesh: record.mesh } : {}),
  ...(typeof record.rdns === 'string' ? { rdns: record.rdns } : {}),
  ...(record.dynamic === true ? { dynamic: true } : {}),
  ...(is_object(record.runtime) ? { runtime: record.runtime } : {}),
})

const send_apply = async (options, node, token, record) => {
  const response = await fetch_of(options)(record_url(node, record.name), {
    method: 'PUT',
    headers: { ...auth_headers(token), 'content-type': 'application/json' },
    body: JSON.stringify(record.spec),
  })
  if (!response.ok) throw new Error('node: apply ' + record.name + ' ' + response.status + ' ' + (await response.text().catch(as_empty)))
}

const report_apply = (records, options, dry) => {
  if (options.json) return print_json({ dryRun: dry, records })
  for (const record of records) console.log((dry ? 'would apply ' : 'applied ') + record.name)
  if (dry) console.log('dry run: no records written')
}

const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)

const print_rows = (rows) => {
  if (rows.length === 0) return console.log('no nodes; run jsrex node add <name> --url <URL>')
  for (const row of rows) console.log(line_of(row))
}

const line_of = (row) => {
  const tokens = Object.entries(row.tokens).map(([kind, token]) => kind + '=' + format_duration(token.expiresIn))
  return [row.default ? '*' : '', row.name, row.url, row.aliases.join(','), row.ssh ? 'ssh' : '', row.signingKey ? 'key' : '', ...tokens]
    .filter(Boolean)
    .join(' ')
}

const print_test = (name, health, auth) => {
  const health_status = health.status != null ? ' (' + health.status + ')' : ''
  console.log(name + ' health ' + (health.ok ? 'ok' : 'fail') + health_status)
  const status = auth.status != null ? ' (' + auth.status + ')' : ''
  const source = auth.source ? ' via ' + auth.source : ''
  const expiry = auth.expiresIn != null ? ' expires in ' + format_duration(auth.expiresIn) : ''
  const reason = auth.reason ? ' ' + auth.reason : ''
  console.log(name + ' auth ' + (auth.ok ? 'ok' : 'fail') + status + source + expiry + reason)
}

const report_sync = (diff, options, dry) => {
  if (options.json) return print_json({ dryRun: dry, changes: diff })
  if (diff.length === 0) return console.log('nodes up to date')
  for (const change of diff) console.log(change_line(change))
  if (dry) console.log('dry run: no changes written')
}

const change_line = (change) => {
  if (change.kind === 'added') return ['add', change.name, change.url ?? ''].filter(Boolean).join(' ')
  if (change.kind === 'removed') return 'remove ' + change.name
  const url = change.url[0] !== change.url[1] ? change.url[0] + ' -> ' + change.url[1] : ''
  const tags =
    JSON.stringify(change.tags[0]) !== JSON.stringify(change.tags[1])
      ? 'tags ' + JSON.stringify(change.tags[0]) + ' -> ' + JSON.stringify(change.tags[1])
      : ''
  return ['update ' + change.name, url, tags].filter(Boolean).join(' ')
}

const write_project = async (io, config, name) => {
  const file = await project_file(io, config.paths().cwd)
  await io.mkdir(dir_of(file))
  await io.writeFile(file, JSON.stringify(project_record(name), null, 2) + '\n')
  await io.chmod(file, 0o644)
  console.log('project node: ' + name + ' (' + file + ')')
}

const project_file = async (io, cwd) => {
  const start = String(cwd ?? '.').replace(/\/+$/, '') || '.'
  let dir = start
  for (;;) {
    const file = dir + '/' + PROJECT
    if (await exists(io, file)) return file
    const parent = dir.slice(0, dir.lastIndexOf('/')) || '/'
    if (parent === dir) return start + '/' + PROJECT
    dir = parent
  }
}

const exists = (io, path) =>
  Promise.resolve().then(() => io.stat(path)).then(as_true).catch(as_false)

const dir_of = (path) => path.slice(0, path.lastIndexOf('/')) || '/'

const cloud_graph_url = (node) => node.url + normalize_root(node.root) + '/graph'

const record_url = (node, name) => node.url + normalize_root(node.root) + '/record/node/' + encodeURIComponent(name)

export const probe_init = (node) => {
  const mesh = node?.mesh?.v4 || node?.mesh?.v6
  if (!mesh) return {}
  return { address: `${bracketed(mesh)}:${MESH_TLS_PORT}`, serverName: new URL(node.url).hostname }
}

const bracketed = (ip) => (ip.includes(':') && !ip.startsWith('[') ? `[${ip}]` : ip)

const normalize_root = (root) => {
  const text = String(root ?? DEFAULT_CLOUD_ROOT)
  if (text === '' || text === '/') return ''
  return (text.startsWith('/') ? text : '/' + text).replace(/\/+$/, '')
}

const auth_headers = (token) => ({ authorization: 'Bearer ' + token })

const auth_reason = (status) => {
  if (status === 200) return null
  if (status === 401) return 'unauthorized'
  if (status === 403) return 'forbidden'
  if (status === 404) return 'no-cloud'
  return 'http'
}

const timeout_signal = (ms) => {
  if (typeof AbortSignal !== 'undefined' && typeof AbortSignal.timeout === 'function') return AbortSignal.timeout(ms)
  if (typeof AbortController === 'undefined' || typeof setTimeout !== 'function') return undefined
  const controller = new AbortController()
  setTimeout(() => controller.abort(), ms)
  return controller.signal
}

const format_duration = (ms) => {
  if (ms == null) return 'unknown'
  if (ms <= 0) return 'expired'
  const minutes = Math.round(ms / 60_000)
  return minutes < 60 ? minutes + 'm' : Math.round(minutes / 60) + 'h'
}

const options = globalThis.__jsrexNode
if (options) await run(options)
