import { authenticate } from '../deploy/auth.js'
import { CLOUD_PATH, STEPS } from './schema/constants.js'
import { materialise } from './schema.js'
import { plan_cloud } from './plan.js'
import { explain, explain_bucket, impact } from './explain.js'
import { remove_zone_record, set_zone_record } from './records.js'

const FORMAT = 'jsrex.cloud/v1'
const READ = 'cloud:read'
const WRITE = 'cloud:write'
const NO_STORE = { 'cache-control': 'no-store' }
const STEP_SCOPES = { dns: 'dns:write', certs: 'certs:write', gate: 'gate:write', gateway: 'gateway:write' }

const the_error = (error) => error
const as_empty = () => []

const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)

const stamp = () => new Date().toISOString()

const key_of = (record) => `${record?.kind ?? ''}:${record?.name ?? ''}`

export function createCloudHandler(config = {}) {
  const { store, keys = [], apps = null, apply = null, issuer, audience, leeway } = config
  const auth = { keys, issuer, audience, leeway, keysOnly: true }
  return async (request) => {
    const principal = await authenticate(request, auth)
    if (principal === null) return error(401, 'unauthorized')
    const url = new URL(request.url, 'http://jsrex.local')
    const action = action_of(request.method)
    if (cloudAllows(principal, action) === false) return error(403, 'forbidden')
    return route(request, { url, path: endpoint_path(url.pathname), principal, store, apps, apply })
  }
}

export const cloudAllows = (principal, action) => {
  const scope = Array.isArray(principal?.scope) ? principal.scope : []
  if (scope.includes('*')) return true
  if (scope.includes(action)) return true
  return action === READ && scope.includes(WRITE)
}

export const applyAllows = (principal, only) => {
  const scope = Array.isArray(principal?.scope) ? principal.scope : []
  if (scope.includes('*')) return true
  return only.every((step) => scope.includes(STEP_SCOPES[step]))
}

const route = (request, ctx) => {
  const path = ctx.path
  if (path === '/graph') return request.method === 'GET' ? get_graph(ctx) : request.method === 'PUT' ? put_graph(request, ctx) : not_found()
  if (path === '/export') return only(request, 'GET') ? get_export(ctx) : not_found()
  if (path === '/hosts') return only(request, 'GET') ? get_hosts(ctx) : not_found()
  if (path === '/plan') return only(request, 'GET') ? get_plan(ctx) : not_found()
  if (path === '/status') return only(request, 'GET') ? get_status(ctx) : not_found()
  if (path === '/explain') return only(request, 'GET') ? get_explain(ctx) : not_found()
  if (path === '/impact') return only(request, 'GET') ? get_impact(ctx) : not_found()
  if (path === '/apply') return only(request, 'POST') ? post_apply(request, ctx) : not_found()
  if (path.startsWith('/zone/')) return zone_route(request, path.split('/').filter(Boolean), ctx)
  return record_route(request, path.split('/').filter(Boolean), ctx)
}

const zone_route = (request, parts, ctx) => {
  if (parts.length !== 3 || parts[0] !== 'zone' || parts[2] !== 'record') return not_found()
  const apex = decodeURIComponent(parts[1])
  if (request.method === 'PUT') return put_zone_record(request, ctx, apex)
  if (request.method === 'DELETE') return delete_zone_record(request, ctx, apex)
  return not_found()
}

const put_zone_record = async (request, ctx, apex) => {
  const body = await body_of(request)
  if (!is_object(body)) return error(400, 'bad-request')
  return record_result(await set_zone_record(ctx.store, apex, body))
}

const delete_zone_record = async (request, ctx, apex) => {
  const owner = ctx.url.searchParams.get('owner')
  const type = ctx.url.searchParams.get('type')
  if (typeof owner !== 'string' || typeof type !== 'string') return error(400, 'bad-request')
  return record_result(await remove_zone_record(ctx.store, apex, owner, type))
}

const record_result = (result) => {
  if (result.ok === true) return json(result.record)
  if (result.code === 'not_found') return not_found()
  if (result.code === 'derived') return error(422, 'derived', { message: result.message })
  return error(422, 'validation', { message: result.message })
}

const only = (request, method) => request.method === method

const record_route = (request, parts, ctx) => {
  if (parts.length !== 3 || parts[0] !== 'record') return not_found()
  const [, kind, name] = parts
  if (request.method === 'GET') return get_record(ctx, kind, name)
  if (request.method === 'PUT') return put_record(request, ctx, kind, name)
  if (request.method === 'DELETE') return delete_record(request, ctx, kind, name)
  return not_found()
}

const get_graph = async (ctx) => {
  const records = await ctx.store.list()
  return json({ revision: await ctx.store.revision(), records })
}

const get_record = async (ctx, kind, name) => {
  const record = await ctx.store.get(kind, name)
  return record === null ? not_found() : json(record)
}

const put_record = async (request, ctx, kind, name) => {
  const ifRevision = revision_header(request)
  if (ifRevision instanceof Error) return error(400, 'bad-request')
  const body = await body_of(request)
  if (body instanceof Error) return error(400, 'bad-request')
  const stored = await ctx.store.put(record_of(kind, name, body, ctx.principal), { ifRevision })
  return stored_result(stored, ctx)
}

const delete_record = async (request, ctx, kind, name) => {
  const ifRevision = revision_header(request)
  if (ifRevision instanceof Error) return error(400, 'bad-request')
  const result = await ctx.store.remove(kind, name, { ifRevision })
  if (result.stale === true) return error(409, 'stale-revision')
  if (result.missing === true) return not_found()
  return new Response(null, { status: 204, headers: { ...NO_STORE, 'x-cloud-revision': String(result.revision) } })
}

const get_export = async (ctx) => {
  const records = await ctx.store.list()
  return json({ format: FORMAT, revision: await ctx.store.revision(), exported: stamp(), records })
}

const put_graph = async (request, ctx) => {
  const ifRevision = revision_header(request)
  if (ifRevision instanceof Error) return error(400, 'bad-request')
  const body = await body_of(request)
  const incoming = incoming_records(body)
  if (incoming === null) return error(400, 'bad-request')
  const records = replace_wanted(ctx.url) ? incoming : merge(await ctx.store.list(), incoming)
  const result = await ctx.store.replace(records, { ifRevision })
  if (result.stale === true) return error(409, 'stale-revision')
  if (result.ok === false) return validation_error(result.errors)
  return json({ revision: result.revision, records: result.records }, 200, { 'x-cloud-revision': String(result.revision) })
}

const get_hosts = async (ctx) => {
  const records = await ctx.store.list()
  const plan = plan_cloud(records, { node: node_option(ctx) })
  return json(plan.routes)
}

const get_plan = async (ctx) => {
  const records = await ctx.store.list()
  const plan = plan_cloud(records, { node: node_option(ctx) })
  return json({
    routes: plan.routes,
    hosts: plan.hosts,
    buckets: plan.buckets,
    dns: plan.dns.text,
    lines: plan.dns.lines,
    certs: plan.certs,
    gateway: plan.gateway,
    gate: plan.gate,
    errors: plan.errors,
  })
}

const get_explain = async (ctx) => {
  const records = await ctx.store.list()
  const bucket = ctx.url.searchParams.get('bucket')
  if (typeof bucket === 'string' && bucket !== '') return json(explain_bucket(records, bucket, { node: node_option(ctx) }))
  const host = ctx.url.searchParams.get('host')
  if (typeof host !== 'string' || host === '') return error(400, 'bad-request')
  return json(explain(records, host, { node: node_option(ctx) }))
}

const get_impact = async (ctx) => {
  const ref = ctx.url.searchParams.get('record')
  if (typeof ref !== 'string' || !ref.includes('/')) return error(400, 'bad-request')
  return json(impact(await ctx.store.list(), ref, { node: node_option(ctx) }))
}

const post_apply = async (request, ctx) => {
  if (typeof ctx.apply !== 'function') return not_wired()
  const body = await body_of(request)
  if (!is_object(body)) return error(400, 'bad-request')
  const only = only_of(body)
  if (only instanceof Error) return error(422, 'validation', { message: only.message })
  if (applyAllows(ctx.principal, only) === false) return error(403, 'forbidden')
  const report = await ctx.apply({
    only,
    dryRun: body.dryRun === true,
    force: body.force === true,
    node: typeof body.node === 'string' ? body.node : node_option(ctx),
    authorization: request.headers.get('authorization'),
  })
  return json(report, report.ok === false ? apply_status(report) : 200)
}

const apply_status = (report) => {
  const code = report.error?.code ?? report.code
  if (code === 'denied') return 403
  if (code === 'validation' || code === 'baseline' || code === 'unmanaged') return 422
  return 502
}

const only_of = (body) => {
  if (body.only === undefined) return STEPS
  if (!Array.isArray(body.only)) return new Error('only must be an array of steps')
  const unknown = body.only.find((step) => !STEPS.includes(step))
  if (unknown !== undefined) return new Error('unknown apply step ' + unknown)
  return body.only.length === 0 ? STEPS : STEPS.filter((step) => body.only.includes(step))
}

const get_status = async (ctx) => {
  const records = await ctx.store.list()
  const plan = plan_cloud(records, { node: node_option(ctx) })
  const deployed = await deployed_hosts(ctx.apps)
  return json({ routes: route_status([...new Set(plan.routes.map((route) => route.host))].sort(), deployed) })
}

const stored_result = async (result, ctx) => {
  if (result.ok === false && result.stale === true) return error(409, 'stale-revision')
  if (result.ok === false) return validation_error(result.errors)
  const revision = Number.isInteger(result.revision) ? result.revision : await ctx.store.revision()
  return json(result, 201, { 'x-cloud-revision': String(revision) })
}

const validation_error = (errors) => {
  const first = Array.isArray(errors) ? errors[0] : undefined
  if (first === undefined) return error(422, 'validation')
  return error(422, 'validation', { record: first.record, path: first.path, message: first.message })
}

const record_of = (kind, name, body, principal) => ({
  kind,
  name,
  revision: 0,
  pinned: is_object(body) && body.pinned === true,
  updated: { at: stamp(), by: principal.id },
  spec: is_object(body) && body.spec !== undefined ? body.spec : body,
})

const incoming_records = (body) => {
  if (Array.isArray(body)) return body
  if (is_object(body) && Array.isArray(body.records)) return body.records
  return null
}

const replace_wanted = (url) => url.searchParams.get('replace') === '1' || url.searchParams.get('replace') === 'true'

const merge = (current, incoming) => {
  const map = new Map(current.map((record) => [key_of(record), record]))
  for (const record of incoming) map.set(key_of(record), record)
  return [...map.values()]
}

const node_option = (ctx) => ctx.url.searchParams.get('node') ?? undefined

const deployed_hosts = async (apps) => {
  const table = typeof apps === 'function' ? apps() : apps
  if (table == null || typeof table.list !== 'function') return []
  const rows = await Promise.resolve(table.list()).catch(as_empty)
  return rows.flatMap((row) => (typeof row?.host === 'string' ? [row.host] : []))
}

const route_status = (desired, deployed) => {
  const want = new Set(desired)
  const have = new Set(deployed)
  return {
    pending: desired.filter((host) => !have.has(host)),
    undeclared: deployed.filter((host) => !want.has(host)).sort(),
    ok: desired.filter((host) => have.has(host)).length,
    drift: [],
  }
}

const revision_header = (request) => {
  const value = request.headers.get('if-revision')
  if (value === null || value === '') return undefined
  const number = Number(value)
  return Number.isInteger(number) && number >= 0 ? number : new Error('bad revision')
}

const body_of = (request) => request.json().catch(the_error)

const action_of = (method) => (method === 'GET' || method === 'HEAD' ? READ : WRITE)

const endpoint_path = (pathname) => {
  if (pathname === CLOUD_PATH) return '/'
  if (pathname.startsWith(`${CLOUD_PATH}/`)) return pathname.slice(CLOUD_PATH.length)
  return pathname
}

const not_found = () => error(404, 'not-found')
const not_wired = () => error(501, 'not-wired')

const error = (status, code, extra = {}) => json({ error: code, ...extra }, status)

const json = (body, status = 200, headers = {}) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { ...NO_STORE, 'content-type': 'application/json; charset=utf-8', ...headers },
  })
