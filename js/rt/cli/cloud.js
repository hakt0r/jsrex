import { env, readFile, writeFile } from '../io.js'
import { fetch } from '../http.js'
import { CLOUD_PATH, DEPLOY_PATH, STEPS } from '../cloud/schema/constants.js'
import { collect_files, push_bundle, by_path } from './bundle.js'
import { create_config } from './config.js'

const DEFAULT_ENTRY = 'index.js'
const DEFAULT_TOKEN_FILE = '/tmp/jsrex-deploy.token'
const STDIN = '/dev/stdin'

const the_error = (error) => error
const as_empty = () => ''
const posix_join = (...parts) => parts.join('/').replace(/\/+/g, '/')

const require_option = (value, name) => {
  if (typeof value !== 'string' || value === '') throw new Error('cloud: ' + name + ' is required')
  return value
}

const read_token_file = (path) => readFile(path, { encoding: 'utf8' }).then((value) => value.trim())

const resolve_token = async (options) => {
  if (options.token) return options.token
  if (options.tokenFile) return read_token_file(options.tokenFile)
  if (options.tokenEnv) return require_option(env(options.tokenEnv), 'env ' + options.tokenEnv)
  return read_token_file(DEFAULT_TOKEN_FILE).catch(missing_token)
}

const missing_token = () => {
  throw new Error('cloud: --token, --token-file or --token-env is required')
}

const auth_headers = (token) => ({ authorization: 'Bearer ' + token })

const context = async (options) => {
  const resolved = await endpoint_context(options)
  const root = resolved.root.startsWith('/') ? resolved.root : '/' + resolved.root
  const deployRoot = resolved.deployRoot.startsWith('/') ? resolved.deployRoot : '/' + resolved.deployRoot
  return {
    endpoint: resolved.url + root,
    url: resolved.url,
    deployRoot,
    projects: resolved.projects,
    token: resolved.token,
    deployToken: resolved.deployToken,
    node: resolved.node,
    json: options.json === true,
    revision: options.revision,
    dry: options.dryRun === true,
  }
}

const node_context = async (options) => {
  const config = create_config()
  const loaded = await config.load()
  if (!loaded.ok) throw new Error('cloud: ' + loaded.error)
  const resolved = options.context?.node == null
    ? config.resolve_node(options, loaded, 'cloud')
    : from_context(options.context.node, 'cloudRoot')
  if (!resolved.ok) throw new Error('cloud: ' + describe(resolved))
  const token = await config.resolve_token({ ...options, operation: 'cloud' }, loaded, { name: resolved.name })
  if (!token.ok) throw new Error('cloud: ' + token.message + ' (run jsrex token mint ' + resolved.name + ' --preset cloud)')
  const deploy = options.context?.node == null
    ? config.resolve_node(options, loaded, 'deploy')
    : from_context(options.context.node, 'deployRoot')
  const deploy_token = await config.resolve_token({ ...options, operation: 'deploy' }, loaded, { name: resolved.name })
  return {
    url: resolved.url,
    root: options.root ?? resolved.root,
    deployRoot: deploy.ok ? deploy.root : DEPLOY_PATH,
    token: token.token,
    deployToken: deploy_token.ok ? deploy_token.token : token.token,
    projects: options.projects ?? options.context?.app?.projects ?? projects_dir(loaded),
    node: resolved.name,
  }
}

const from_context = (node, root) => ({ ok: true, name: node.name, url: node.url, root: node[root] })

const endpoint_context = async (options) => {
  if (options.node != null || options.to == null) return node_context(options)
  if (options.context?.node) {
    const node = options.context.node
    return {
      url: node.url,
      root: options.root ?? node.cloudRoot,
      deployRoot: node.deployRoot,
      token: await resolve_token(options),
      deployToken: await resolve_token(options),
      projects: options.projects ?? options.context.app?.projects ?? projects_dir(null),
    }
  }
  const to = require_option(options.to, 'to').replace(/\/+$/, '')
  const token = await resolve_token(options)
  return {
    url: to,
    root: options.root ?? CLOUD_PATH,
    deployRoot: DEPLOY_PATH,
    token,
    deployToken: token,
    projects: projects_dir(null),
  }
}

const projects_dir = (loaded) => posix_join(loaded?.paths?.cwd ?? env('PWD') ?? '.', loaded?.project?.projects ?? 'projects')

const describe = (resolved) =>
  Array.isArray(resolved.nodes) && resolved.nodes.length > 0
    ? resolved.message + ': ' + resolved.nodes.join(', ')
    : resolved.message

const endpoint_of = (ctx, path) => ctx.endpoint + path

const get_json = async (ctx, path) => {
  const response = await fetch(endpoint_of(ctx, path), { headers: auth_headers(ctx.token) })
  if (!response.ok) throw await failure(response)
  return response.json()
}

const send = async (ctx, path, init) => {
  const response = await fetch(endpoint_of(ctx, path), {
    ...init,
    headers: { ...auth_headers(ctx.token), ...(init.headers ?? {}) },
  })
  if (!response.ok) throw await failure(response)
  return response
}

const failure = async (response) => {
  const text = await response.text().catch(as_empty)
  return new Error('cloud: ' + response.status + ' ' + text)
}

const print_json = (value) => console.log(JSON.stringify(value, null, 2))

const print_record = (record) => print_json(record)

const print_records = (records) => {
  for (const record of records) console.log(`${record.kind}/${record.name} revision ${record.revision}`)
}

const read_source = (file) => {
  if (file === '-') return readFile(STDIN, { encoding: 'utf8' })
  if (typeof file !== 'string' || file === '') throw new Error('cloud: --file <FILE|-> is required')
  return readFile(file, { encoding: 'utf8' })
}

const parse_json = (text, what) => {
  const invalid = () => {
    throw new Error('cloud: ' + what + ' is not valid JSON')
  }
  return Promise.resolve().then(() => JSON.parse(text)).catch(invalid)
}

const pair_of = (value) => {
  const [kind, name] = String(value ?? '').split('/')
  if (!kind || !name) throw new Error('cloud: expected <kind>/<name>')
  return [kind, name]
}

const record_path = (value) => {
  const [kind, name] = pair_of(value)
  return '/record/' + encodeURIComponent(kind) + '/' + encodeURIComponent(name)
}

const run_show = async (ctx, selector) => {
  if (!selector) {
    const graph = await get_json(ctx, ctx.json ? '/export' : '/graph')
    return ctx.json ? print_json(graph) : print_records(graph.records)
  }
  if (selector.includes('/')) {
    const record = await get_json(ctx, record_path(selector))
    return ctx.json ? print_json(record) : print_record(record)
  }
  const graph = await get_json(ctx, '/graph')
  const matched = selector.startsWith('@') ? tagged(graph.records, selector) : kinded(graph.records, selector)
  return ctx.json ? print_json(matched) : print_records(matched)
}

const tagged = (records, tag) => records.filter((record) => Array.isArray(record.spec?.tags) && record.spec.tags.includes(tag))
const kinded = (records, kind) => records.filter((record) => record.kind === kind)

const run_get = async (ctx, value) => {
  const record = await get_json(ctx, record_path(value))
  return ctx.json ? print_json(record) : print_record(record)
}

const run_put = async (ctx, options, value) => {
  const body = await parse_json(await read_source(options.file), 'the spec')
  const spec = body && typeof body === 'object' && body.spec !== undefined ? body.spec : body
  if (ctx.dry) return print_json(spec)
  const headers = { 'content-type': 'application/json' }
  if (Number.isInteger(ctx.revision)) headers['if-revision'] = String(ctx.revision)
  const response = await send(ctx, record_path(value), { method: 'PUT', headers, body: JSON.stringify(spec) })
  const record = response.status === 204 ? null : await response.json().catch(the_error)
  const revision = response.headers.get('x-cloud-revision')
  if (ctx.json) return print_json(record ?? { revision })
  console.log('revision ' + (revision ?? record?.revision ?? '?'))
}

const run_rm = async (ctx, options, value) => {
  const headers = {}
  if (Number.isInteger(ctx.revision)) headers['if-revision'] = String(ctx.revision)
  if (ctx.dry) return console.log('remove ' + value)
  await send(ctx, record_path(value), { method: 'DELETE', headers })
  console.log('removed ' + value)
}

const run_export = async (ctx, options, file) => {
  if (options.snapshot) throw new Error('cloud: export --snapshot is not wired in WS1')
  const body = await get_json(ctx, '/export')
  const text = JSON.stringify(body, null, 2) + '\n'
  if (!file) return console.log(text.trimEnd())
  await writeFile(file, text)
  console.log(file)
}

const run_import = async (ctx, options, file) => {
  const body = await parse_json(await read_source(file), 'the import file')
  const export_body = Array.isArray(body) ? { format: 'jsrex.cloud/v1', records: body } : body
  if (ctx.dry) return print_json(export_body)
  const search = options.replace ? '?replace=1' : ''
  const response = await send(ctx, '/graph' + search, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(export_body),
  })
  const result = await response.json().catch(the_error)
  if (ctx.json) return print_json(result)
  console.log('revision ' + (response.headers.get('x-cloud-revision') ?? result?.revision ?? '?'))
}

const run_hosts = async (ctx) => {
  const hosts = await get_json(ctx, '/hosts')
  if (ctx.json) return print_json(hosts)
  for (const host of hosts) console.log(`${host.host} ${host.app} ${host.scope}`)
}

const run_plan = async (ctx) => {
  const plan = await get_json(ctx, '/plan')
  if (ctx.json) return print_json(plan)
  console.log(String(plan.dns ?? '').trimEnd())
}

const run_status = async (ctx) => {
  const status = await get_json(ctx, '/status')
  if (ctx.json) return print_json(status)
  const routes = status.routes ?? {}
  console.log(`ok ${routes.ok ?? 0} pending ${(routes.pending ?? []).length} undeclared ${(routes.undeclared ?? []).length} drift ${(routes.drift ?? []).length}`)
}

const run_deploy = async (ctx, options) => {
  const source = graph_source(ctx, options)
  const [routes, graph] = await Promise.all([get_json(source.ctx, source.hosts), get_json(source.ctx, '/graph')])
  const entries = entries_of(graph?.records)
  const only = selected_apps(options.only)
  for (const [app, hosts] of grouped_routes(routes)) {
    if (only.size === 0 || only.has(app)) await deploy_app(ctx, app, hosts, entries.get(app) ?? DEFAULT_ENTRY, options)
  }
}

// A deploy node that does not host the cloud control plane reads its plan from
// the node that does, while the bundle still goes to the node being deployed.
const graph_source = (ctx, options) => {
  if (options.graph == null) return { ctx, hosts: '/hosts' }
  const url = String(options.graph).replace(/\/+$/, '')
  const node = ctx.node == null ? '' : '?node=' + encodeURIComponent(ctx.node)
  return { ctx: { ...ctx, url, endpoint: url + CLOUD_PATH }, hosts: '/hosts' + node }
}

const entries_of = (records) =>
  new Map((Array.isArray(records) ? records : [])
    .filter((record) => record.kind === 'app')
    .map((record) => [record.name, record.spec?.entry ?? DEFAULT_ENTRY]))

const selected_apps = (value) =>
  new Set(String(value ?? '').split(',').map((entry) => entry.trim()).filter(Boolean))

const grouped_routes = (routes) => {
  const groups = new Map()
  for (const route of Array.isArray(routes) ? routes : []) {
    groups.set(route.app, [...(groups.get(route.app) ?? []), route.host])
  }
  return [...groups].sort((left, right) => (left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : 0))
}

const deploy_app = async (ctx, app, hosts, entry, options) => {
  const dir = posix_join(options.projects ?? ctx.projects, app)
  const files = (await collect_files(dir)).sort(by_path)
  if (files.length === 0) return console.log('skip ' + app + ' (no ' + dir + ')')
  if (ctx.dry) return console.log('would deploy ' + app + ' to ' + hosts.join(', '))
  for (const host of hosts) {
    await push_bundle({ endpoint: ctx.url + ctx.deployRoot, host, entry, token: ctx.deployToken, files })
    console.log('deployed ' + host + ' (' + app + ')')
  }
}

const STEP_SCOPES = { dns: 'dns:write', certs: 'certs:write', gate: 'gate:write', gateway: 'gateway:write' }

const steps_of = (options) => {
  if (options.all === true) return undefined
  const steps = STEPS.filter((step) => options[step] === true)
  return steps.length > 0 ? steps : undefined
}

const needs_of = (options) => {
  const steps = steps_of(options) ?? STEPS
  return steps.map((step) => STEP_SCOPES[step]).join(', ')
}

const run_apply = async (ctx, options) => {
  const body = { only: steps_of(options), dryRun: ctx.dry, force: options.force === true, node: ctx.node }
  const response = await fetch(endpoint_of(ctx, '/apply'), {
    method: 'POST',
    headers: { ...auth_headers(ctx.token), 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
  const report = await response.json().catch(the_error)
  if (report instanceof Error) return failure(response)
  print_apply(report, ctx)
  if (!response.ok) throw new Error('cloud: apply failed: ' + (report.error ?? response.status) + ' (needs ' + needs_of(options) + ')')
  if (report.ok === false) throw new Error('cloud: apply failed: ' + (report.error?.code ?? report.code ?? response.status))
}

const print_apply = (report, ctx) => {
  if (report.ok === false || ctx.json) return print_json(report)
  if (report.dryRun === true && typeof report.dns?.text === 'string') console.log(report.dns.text.trimEnd())
  print_summary(report)
}

const print_summary = (report) => {
  for (const step of report.only ?? []) console.log(`${step} ${step_state(report[step])}`)
}

const step_state = (step) => {
  if (step?.ok === false) return 'error ' + (step.code ?? '')
  return step?.changed === false ? 'unchanged' : 'applied'
}

const run_explain = async (ctx, options) => {
  const query = options.bucket
    ? '/explain?bucket=' + encodeURIComponent(require_option(options.bucket, 'bucket'))
    : '/explain?host=' + encodeURIComponent(require_option(options.operand, 'host'))
  const value = await get_json(ctx, query)
  if (ctx.json) return print_json(value)
  return options.bucket ? print_bucket(value) : print_explain(value)
}

const print_bucket = (value) => {
  if (value.row === null) return console.log(`${value.bucket} -> unknown bucket`)
  console.log(`${value.bucket} -> ${value.row.host} (source ${value.row.source})`)
  console.log(`hosts ${value.row.hosts.join(', ')}`)
  console.log(`access ${value.row.public ? 'public' : 'gated ' + JSON.stringify(value.row.require)}`)
  console.log(`dns ${value.dns.lines.length} certs ${value.certs.map((cert) => cert.name).join(',') || '-'}`)
  if (value.dns.text !== '') console.log(value.dns.text)
}

const print_explain = (value) => {
  console.log(`${value.host} -> ${value.route.app ?? 'unrouted'} ${value.route.scope ?? ''}`.trimEnd())
  console.log(`gate ${gate_label(value.gate)}`)
  console.log(`dns ${value.dns.lines.length} certs ${value.certs.map((cert) => cert.name).join(',') || '-'}`)
  if (value.dns.text !== '') console.log(value.dns.text)
}

const gate_label = (gate) => {
  if (gate === null) return 'none'
  if (gate.public === true) return 'public'
  return 'gated ' + JSON.stringify(gate.require)
}

const run_impact = async (ctx, ref) => {
  const value = await get_json(ctx, '/impact?record=' + encodeURIComponent(require_option(ref, 'record')))
  return print_json(value)
}

const DNS_TYPES = new Set(['A', 'AAAA', 'CNAME', 'MX', 'TXT', 'NS', 'SRV', 'PTR'])

const run_dns = async (ctx, options, operands) => {
  const [op, zone, owner, type, value] = operands
  if (op === 'add') return dns_add(ctx, options, { zone, owner, type, value })
  if (op === 'rm') return dns_remove(ctx, options, { zone, owner, type })
  throw new Error('cloud: dns needs add or rm')
}

const dns_add = async (ctx, options, { zone, owner, type, value }) => {
  const entry = record_entry(owner, type, value, options.ttl)
  const saved = await zone_record_call(ctx, zone, { method: 'PUT', body: JSON.stringify(entry) })
  return report_saved(ctx, options, zone, `${entry.type} ${entry.owner}`, saved)
}

const dns_remove = async (ctx, options, { zone, owner, type }) => {
  const entry = remove_entry(owner, type)
  const query = `?owner=${encodeURIComponent(entry.owner)}&type=${encodeURIComponent(entry.type)}`
  const saved = await zone_record_call(ctx, zone, { method: 'DELETE', query })
  return report_saved(ctx, options, zone, `removed ${entry.type} ${entry.owner}`, saved)
}

const record_entry = (owner, type, value, ttl) => {
  const record = remove_entry(owner, type)
  record.value = require_option(value, 'value')
  if (Number.isInteger(ttl)) record.ttl = ttl
  return record
}

const remove_entry = (owner, type) => ({
  owner: require_option(owner, 'owner'),
  type: record_type(type),
})

const record_type = (type) => {
  const kind = require_option(type, 'type').toUpperCase()
  if (!DNS_TYPES.has(kind)) throw new Error('cloud: unknown record type ' + type)
  return kind
}

const zone_record_call = async (ctx, zone, init) => {
  const path = '/zone/' + encodeURIComponent(require_option(zone, 'zone')) + '/record' + (init.query ?? '')
  const response = await send(ctx, path, { method: init.method, headers: { 'content-type': 'application/json' }, body: init.body })
  return response.json().catch(the_error)
}

const report_saved = async (ctx, options, zone, detail, saved) => {
  const applied = options.noPublish === true ? null : await publish_dns(ctx)
  if (ctx.json) return print_json({ zone, detail, record: saved, apply: applied })
  console.log(`${detail} in ${zone} revision ${saved?.revision ?? '?'}${applied ? ', published seq ' + applied.dns?.seq : ', not published'}`)
}

const publish_dns = async (ctx) => {
  const response = await send(ctx, '/apply', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ only: ['dns'], force: true }),
  })
  return response.json()
}

const run = async (options) => {
  const ctx = await context(options)
  const verb = require_option(options.verb, 'verb')
  if (verb === 'show') return run_show(ctx, options.operand)
  if (verb === 'get') return run_get(ctx, options.operand)
  if (verb === 'put') return run_put(ctx, options, options.operand)
  if (verb === 'rm') return run_rm(ctx, options, options.operand)
  if (verb === 'export') return run_export(ctx, options, options.operand)
  if (verb === 'import') return run_import(ctx, options, options.operand)
  if (verb === 'hosts') return run_hosts(ctx)
  if (verb === 'plan') return run_plan(ctx)
  if (verb === 'status') return run_status(ctx)
  if (verb === 'deploy') return run_deploy(ctx, options)
  if (verb === 'apply') return run_apply(ctx, options)
  if (verb === 'explain') return run_explain(ctx, options)
  if (verb === 'impact') return run_impact(ctx, options.operand)
  if (verb === 'dns') return run_dns(ctx, options, options.operands ?? [])
  throw new Error('cloud: unknown verb ' + verb)
}

const options = globalThis.__jsrexCloud
if (!options) throw new Error('cloud: __jsrexCloud is not set')
await run(options)
