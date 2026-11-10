import { cells } from '../cells.js'
import { stat, writeFile } from '../io.js'
import { Response } from '../net/response.js'
import { effect } from '../signals.js'
import { TERMINATED, Worker } from '../workers.js'
import { DEFAULT_ORPHAN_TTL, openObjects } from './objects.js'
import {
  allocate_channel,
  channel_base,
  normalize_dir,
  normalize_host,
  normalize_record,
  parse_record,
  record_of,
} from './record.js'
import { resolve_route } from './routing.js'
import { gc_versions, rollback as rollback_bundle, versions as bundle_versions } from './versions.js'
import { adopt_websocket } from './websocket.js'

const DECODER = new TextDecoder()
const READY_TIMEOUT = 10_000
const FORWARD_TIMEOUT = 30_000
const DEFAULT_LEASE_TTL = 30_000
const MIN_RENEW_INTERVAL = 1_000
const RENEW_DIVISOR = 3
const NOT_OWNER = 'not_owner'

const the_error = (error) => error
const noop = () => {}

const random_hex = () => {
  const bytes = new Uint8Array(8)
  globalThis.crypto.getRandomValues(bytes)
  return [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('')
}

const default_owner = () => `jsrex-${random_hex()}`

const positive = (value, fallback) => {
  const number = Number(value)
  return Number.isFinite(number) && number > 0 ? Math.floor(number) : fallback
}

const lease_ttl = (ttl) => positive(ttl, DEFAULT_LEASE_TTL)

const renew_every = (interval, ttl) => positive(interval, Math.max(MIN_RENEW_INTERVAL, Math.floor(ttl / RENEW_DIVISOR)))

const not_owner = () => {
  const error = new Error('rt:apps: not owner')
  error.status = 503
  error.code = NOT_OWNER
  return error
}
const not_a_dir = () => false
const not_a_file = () => false
const not_found = () => Response.text('Not Found', { status: 404 })
const bad_gateway = () => Response.text('Bad Gateway', { status: 502 })
const gateway_timeout = () => Response.text('Gateway Timeout', { status: 504 })

export async function openApps(options = {}) {
  const cell =
    options.cell ??
    (await cells.open({
      class: 'apps',
      id: options.name ?? 'routes',
      memory: options.memory === true,
    }))
  const state = {
    cell,
    root: options.root == null ? null : normalize_dir(String(options.root)),
    routes: new Map(),
    channels: new Set(),
    objects: await openObjects({ cell }),
    lease: null,
    leaseOptions: null,
    lost: null,
    fenced: false,
    epoch: cell.epoch ?? 0,
    renewTimer: null,
    gcTimer: null,
    gcTail: null,
    gcOptions: options.gc ?? null,
    onGc: typeof options.onGc === 'function' ? options.onGc : null,
    onLeaseLost: typeof options.onLeaseLost === 'function' ? options.onLeaseLost : null,
    orphanTtl: options.orphanTtl ?? DEFAULT_ORPHAN_TTL,
  }
  if (options.lease != null) await acquire_lease(state, options.lease)
  if (options.gc != null) start_gc(state)
  state.push = (record) => push(state, record)
  return {
    handler: (request) => handle(state, request),
    push: (record) => push(state, record),
    remove: (host) => remove(state, host),
    list: (list_options) => list(state, list_options),
    load: () => load(state),
    close: () => close(state),
    versions: (host) => bundle_versions(state, host),
    rollback: (host) => rollback_bundle(state, host),
    gc: (gc_options) => gc(state, gc_options ?? state.gcOptions ?? {}),
    acquireLease: (lease_options) => acquire_lease(state, lease_options ?? state.leaseOptions ?? {}),
    renewLease: () => renew_lease(state),
    releaseLease: () => release_lease(state),
    get owner() {
      return state.lease?.owner ?? null
    },
    get epoch() {
      return state.lease?.epoch ?? state.epoch
    },
    get leased() {
      return state.lease !== null && state.lost === null
    },
    get fenced() {
      return state.fenced
    },
    objects: state.objects,
    put: (record) => state.objects.put(record),
    get: (hash) => state.objects.get(hash),
    delete: (hash) => state.objects.delete(hash),
    purge: (query) => state.objects.purge(query),
    listObjects: () => state.objects.list(),
  }
}

async function push(state, input, options = {}) {
  const record = normalize_record(input, state.root)
  const existing = state.routes.get(record.host)
  if (existing?.version === record.version) return record_of(existing)
  const channel = allocate_channel(channel_base(record.host, record.version), state.channels)
  const worker = await start_worker(record, channel)
  state.channels.add(channel)
  const ready = await await_ready(record, worker).catch(the_error)
  if (ready instanceof Error) return abort_start(state, channel, worker, ready)
  const persisted = options.persist === false ? null : await persist(state, record).catch(the_error)
  if (persisted instanceof Error) return abort_start(state, channel, worker, persisted)
  const entry = { ...record, channel, worker, websocket: ready?.websocket === true }
  watch_state(entry)
  state.routes.set(record.host, entry)
  if (existing) stop(state, existing)
  return record_of(entry)
}

const abort_start = async (state, channel, worker, error) => {
  state.channels.delete(channel)
  await worker.shutdown().catch(noop)
  throw error
}

async function remove(state, host) {
  const key = normalize_host(host)
  const entry = state.routes.get(key)
  await delete_route(state, key)
  state.routes.delete(key)
  if (entry) await stop(state, entry)
  await state.cell.commit()
}

function list(state, options) {
  const wants_objects = options === 'objects' || options?.kind === 'objects' || options?.objects === true
  if (wants_objects) return state.objects.list()
  return [...state.routes.values()].map(record_of)
}

async function load(state) {
  await state.objects.load()
  const rows = await state.cell.scan('route:')
  for (const [key, value] of rows) {
    const record = parse_record(value, state.root)
    if (record === null) {
      console.error(`rt:apps: ignoring malformed route ${DECODER.decode(key)}`)
      continue
    }
    if (!(await is_directory(record.dir))) {
      console.error(`rt:apps: deployment dir is missing ${record.dir}`)
      continue
    }
    await push(state, record, { persist: false })
  }
  const reclaimed = await state.objects.reclaim({ ttl: state.orphanTtl })
  if (reclaimed.removed > 0) console.error(`rt:apps: reclaimed ${reclaimed.removed} orphan body record(s)`)
}

async function close(state) {
  clear_renew(state)
  clear_gc(state)
  await release_lease(state).catch(noop)
  const entries = [...state.routes.values()]
  state.routes.clear()
  await Promise.all(entries.map((entry) => stop(state, entry)))
  state.channels.clear()
}

// The upgrade answer must be synchronous: the transport recognises an upgrade
// only on a returned response, never on a promise that resolves to one.
function handle(state, request) {
  const match = resolve_route(state, request)
  if (match === null) return not_found()
  if (match.kind === 'object') return serve_object(state, request, match.record)
  const { entry } = match
  if (entry.worker.terminated) return bad_gateway()
  const upgraded = adopt_websocket(request, entry)
  if (upgraded !== null) return upgraded
  return forward_request(request, entry)
}

const forward_request = async (request, entry) => {
  const response = await forward_with_deadline(request, entry).catch(the_error)
  return response instanceof Error ? bad_gateway() : response
}

const serve_object = async (state, request, record) => {
  if (record.worker) return serve_worker_object(state, request, record.worker)
  const body = await state.objects.body(record.hash).catch(the_error)
  if (body === null || body instanceof Error) return not_found()
  return new Response(request.method === 'HEAD' ? null : body, { status: 200, headers: record.headers })
}

const serve_worker_object = async (state, request, worker) => {
  const entry = state.routes.get(normalize_host(worker))
  if (entry === undefined || entry.worker.terminated) return bad_gateway()
  const response = await forward_with_deadline(request, entry).catch(the_error)
  return response instanceof Error ? bad_gateway() : response
}

const gc = (state, options = {}) => {
  const run = (state.gcTail ?? Promise.resolve()).then(
    () => gc_now(state, options),
    () => gc_now(state, options),
  )
  state.gcTail = run.then(noop, noop)
  return run.then((report) => notify_gc(state, report))
}

const gc_now = async (state, options) => {
  const objects = await state.objects.gc(options)
  const versions = await gc_versions(state, options)
  return { objects, versions }
}

const notify_gc = async (state, report) => {
  if (state.onGc !== null) await Promise.resolve().then(() => state.onGc(report)).catch(noop)
  return report
}

const start_gc = (state) => {
  const interval = positive(state.gcOptions?.interval, 0)
  if (interval === 0) return
  clear_gc(state)
  state.gcTimer = setInterval(() => gc(state, state.gcOptions).catch(noop), interval)
  state.gcTimer?.unref?.()
}

const clear_gc = (state) => {
  if (state.gcTimer === null) return
  clearInterval(state.gcTimer)
  state.gcTimer = null
}

const acquire_lease = async (state, options = {}) => {
  state.fenced = true
  state.leaseOptions = { ...options }
  if (state.lease !== null) return state.lease
  const ttl = lease_ttl(options.ttl)
  const lease = await state.cell.lease({ owner: options.owner ?? default_owner(), ttl })
  track_lease(state, lease)
  start_renew(state, ttl, options.renewInterval)
  return lease
}

const track_lease = (state, lease) => {
  state.lease = lease
  state.lost = null
  state.epoch = lease.epoch
}

const renew_lease = async (state) => {
  const lease = state.lease
  if (lease === null) return null
  const renewed = await state.cell.renew(lease).catch(the_error)
  if (renewed instanceof Error) {
    lose_lease(state, renewed)
    throw renewed
  }
  track_lease(state, renewed)
  return renewed
}

const release_lease = async (state) => {
  const lease = state.lease
  clear_renew(state)
  state.lease = null
  if (lease === null) return null
  await state.cell.release(lease)
  return lease
}

const lose_lease = (state, error) => {
  state.lease = null
  if (state.lost === null) state.lost = error
  clear_renew(state)
  if (state.onLeaseLost === null) return
  Promise.resolve().then(() => state.onLeaseLost(error)).catch(noop)
}

const start_renew = (state, ttl, interval) => {
  clear_renew(state)
  const every = renew_every(interval, ttl)
  state.renewTimer = setInterval(() => renew_lease(state).catch(noop), every)
  state.renewTimer?.unref?.()
}

const clear_renew = (state) => {
  if (state.renewTimer === null) return
  clearInterval(state.renewTimer)
  state.renewTimer = null
}

const forward_with_deadline = (request, entry) => {
  const { promise, resolve } = Promise.withResolvers()
  const abort = new AbortController()
  let done = false
  let timer = null
  const finish = (value) => {
    if (done) return
    done = true
    if (timer !== null) clearTimeout(timer)
    resolve(value)
  }
  const on_error = (error) => finish(error)
  const on_answer = (response) => {
    if (!done) return finish(response)
    discard(response)
  }
  const expired = () => {
    abort.abort(gateway_timeout())
    finish(gateway_timeout())
  }
  timer = setTimeout(expired, FORWARD_TIMEOUT)
  request.forward(entry.channel, { signal: abort.signal }).then(on_answer, on_error).catch(noop)
  return promise
}

const discard = (response) => {
  if (response?.isStream) response.body.cancel().catch(noop)
}

const persist = (state, record) => {
  const key = `route:${record.host}`
  const value = JSON.stringify(record)
  const write = state.fenced ? put_if(state, key, value) : state.cell.put(key, value)
  return write.then(() => state.cell.commit())
}

const delete_route = (state, host) => {
  const key = `route:${host}`
  return state.fenced ? delete_if(state, key) : state.cell.delete(key)
}

const put_if = async (state, key, value) => {
  const lease = state.lease
  if (lease === null) throw not_owner()
  const result = await state.cell.put_if(key, value, lease).catch(the_error)
  if (result instanceof Error) fail_write(state, result)
}

const delete_if = async (state, key) => {
  const lease = state.lease
  if (lease === null) throw not_owner()
  const result = await state.cell.delete_if(key, lease).catch(the_error)
  if (result instanceof Error) fail_write(state, result)
}

const fail_write = (state, error) => {
  lose_lease(state, error)
  throw error
}

const is_directory = (path) => stat(path).then((info) => info.is_dir === true).catch(not_a_dir)

const is_file = (path) => stat(path).then((info) => info.is_file === true).catch(not_a_file)

const stop = (state, entry) => {
  entry.stop?.()
  return entry.worker.shutdown().catch(noop).then(() => state.channels.delete(entry.channel))
}

const await_ready = (record, worker) =>
  new Promise((resolve, reject) => {
    let settled = false
    let timer = null
    let stop = null
    const finish = (failure, message = null) => {
      if (settled) return
      settled = true
      stop?.()
      if (timer !== null) clearTimeout(timer)
      if (failure instanceof Error) reject(failure)
      else resolve(message)
    }
    const on_ready = (message) => finish(null, message)
    const on_terminated = () => finish(readiness_failure(record.host, 'terminated before becoming ready'))
    const on_timeout = () => finish(readiness_failure(record.host, 'did not become ready'))
    const check = () => {
      const failure = startup_error(worker.messages.value)
      if (failure !== null) return finish(startup_failure(record.host, failure))
      if (worker.state.value === TERMINATED) return on_terminated()
      const message = worker.messages.value.find((candidate) => is_ready(candidate, record))
      if (message !== undefined) return on_ready(message)
    }
    timer = setTimeout(on_timeout, READY_TIMEOUT)
    stop = effect(check)
    if (settled) stop()
  })

const is_ready = (message, record) =>
  message?.ready === true && message.dir === record.dir && message.host === record.host

const startup_error = (messages) =>
  messages.find((message) => typeof message?.__jsrexStartupError === 'string')?.__jsrexStartupError ??
  null

const startup_failure = (host, message) => {
  const error = new Error(`rt:apps: worker for ${host} failed to start: ${message}`)
  error.status = 502
  return error
}

const readiness_failure = (host, reason) => {
  const error = new Error(`rt:apps: worker for ${host} ${reason}`)
  error.status = 502
  return error
}

const watch_state = (entry) => {
  let reported = false
  entry.stop = effect(() => {
    if (entry.worker.state.value !== TERMINATED || reported) return
    reported = true
    console.error(`rt:apps: worker for ${entry.host} terminated`)
  })
}

const start_worker = async (record, channel) => {
  const path = harness_path(record.dir)
  await writeFile(path, harness_source(record, channel))
  const import_map = await bundle_import_map(record.dir)
  return new Worker(path, { name: `app:${record.host}`, importMap: import_map })
}

const bundle_import_map = async (dir) => {
  const path = `${dir === '/' ? '' : dir}/importmap.json`
  return (await is_file(path)) ? path : null
}

const harness_path = (dir) => `${dir === '/' ? '' : dir}/__jsrex_app.js`

const harness_source = (record, channel) => {
  const module_entry = /\.[cm]?js$/.test(record.entry)
  const app = module_entry
    ? `import * as app from ${JSON.stringify(`./${record.entry}`)}`
    : 'const app = {}'
  return [
    "import { runApp } from 'rt:apps'",
    app,
    `runApp(app, ${JSON.stringify({ channel, dir: record.dir, host: record.host })})`,
    '',
  ].join('\n')
}
