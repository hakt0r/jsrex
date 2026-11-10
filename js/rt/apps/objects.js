import { cells } from '../cells.js'
import { normalize_host } from './record.js'

const ENCODER = new TextEncoder()
const DECODER = new TextDecoder()
const HEX = '0123456789abcdef'
const SHA = 'SHA-256'
const OBJECT_PREFIX = 'object:'
const BODY_PREFIX = 'body:'
const BODY_META_PREFIX = 'body-meta:'
export const DEFAULT_ORPHAN_TTL = 604_800
const MAX_RECORDS = 10_000

const record_limit = (value) => (Number.isFinite(value) && value > 0 ? Math.floor(value) : MAX_RECORDS)

const as_empty = () => []
const not_found = () => null

const fail = (message) => {
  throw new TypeError(`rt:apps: ${message}`)
}

const require_text = (value, label) => {
  if (typeof value !== 'string' || value.length === 0) fail(`${label} must be a non-empty string`)
  return value
}

const to_bytes = (value) => {
  if (typeof value === 'string') return ENCODER.encode(value)
  if (value instanceof Uint8Array) return new Uint8Array(value)
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength))
  }
  if (value instanceof ArrayBuffer) return new Uint8Array(value.slice(0))
  return null
}

const to_hex = (bytes) => {
  let text = ''
  for (const byte of bytes) text += HEX[(byte >> 4) & 0xf] + HEX[byte & 0xf]
  return text
}

const sha256 = async (bytes) => to_hex(new Uint8Array(await globalThis.crypto.subtle.digest(SHA, bytes)))

const normalize_path = (path) => {
  const text = String(path ?? '/')
  return text.startsWith('/') ? text : `/${text}`
}

const normalize_headers = (headers) => {
  if (headers == null) return {}
  const entries = typeof headers.entries === 'function' ? headers.entries() : Object.entries(headers)
  return Object.fromEntries([...entries].map(([key, value]) => [String(key).toLowerCase(), String(value)]))
}

const normalize_ttl = (ttl) => {
  const seconds = Number(ttl)
  return Number.isFinite(seconds) && seconds > 0 ? Math.floor(seconds) : 0
}

const route_id = (record) => JSON.stringify([record.host, record.method, record.path])

const object_key = (id) => `${OBJECT_PREFIX}${id}`

const body_key = (hash) => `${BODY_PREFIX}${hash}`

const body_meta_key = (hash) => `${BODY_META_PREFIX}${hash}`

const newest = (records) =>
  records.reduce((best, record) => (best === null || record.created > best.created ? record : best), null)

const hash_matches = (state, hash) => [...state.records.values()].filter((record) => record.hash === hash)

const route_matches = (state, query) => {
  const host = normalize_host(query.host)
  const method = String(query.method ?? 'GET').toUpperCase()
  const path = normalize_path(query.path)
  const record = state.records.get(route_id({ host, method, path }))
  return record === undefined ? [] : [record]
}

const matching = (state, query) => {
  if (typeof query === 'string') return hash_matches(state, query)
  if (query?.hash != null && query.host == null) return hash_matches(state, String(query.hash))
  return route_matches(state, query)
}

const normalize_meta = async (input = {}) => {
  const body = to_bytes(input.body)
  if (body === null) fail('body must be bytes or a string')
  const hash = await sha256(body)
  return {
    body,
    meta: {
      hash,
      host: normalize_host(require_text(input.host, 'host')),
      path: normalize_path(input.path),
      method: String(input.method ?? 'GET').toUpperCase(),
      headers: normalize_headers(input.headers),
      tag: input.tag == null ? null : String(input.tag),
      ttl: normalize_ttl(input.ttl),
      temporary: input.temporary === true,
      worker: input.worker == null ? null : normalize_host(String(input.worker)),
      created: Date.now(),
      size: body.length,
    },
  }
}

const parse_meta = (value) => {
  if (value == null) return null
  try {
    const meta = JSON.parse(DECODER.decode(value))
    return meta && typeof meta.hash === 'string' ? meta : null
  } catch {
    return null
  }
}

const parse_created = (value) => {
  if (value == null) return null
  try {
    const meta = JSON.parse(DECODER.decode(value))
    return Number.isFinite(meta?.created) ? meta.created : null
  } catch {
    return null
  }
}

export const is_expired = (record, now = Date.now()) =>
  record.ttl > 0 && record.created + record.ttl * 1000 <= now

async function load(state) {
  const rows = await state.cell.scan(OBJECT_PREFIX).catch(as_empty)
  state.records.clear()
  state.bodies.clear()
  state.bodyTimes.clear()
  for (const [, value] of rows) {
    const meta = parse_meta(value)
    if (meta === null) continue
    state.records.set(route_id(meta), meta)
    state.bodies.add(meta.hash)
  }
  const times = await state.cell.scan(BODY_META_PREFIX).catch(as_empty)
  for (const [key, value] of times) {
    const hash = DECODER.decode(key).slice(BODY_META_PREFIX.length)
    const created = parse_created(value)
    if (created !== null) state.bodyTimes.set(hash, created)
  }
}

async function release_body(state, hash) {
  const referenced = [...state.records.values()].some((record) => record.hash === hash)
  if (referenced) return
  state.bodies.delete(hash)
  state.bodyTimes.delete(hash)
  await state.cell.delete(body_key(hash))
  await state.cell.delete(body_meta_key(hash))
}

async function put(state, input) {
  const { body, meta } = await normalize_meta(input)
  const id = route_id(meta)
  const previous = state.records.get(id)
  if (!state.bodies.has(meta.hash)) {
    await state.cell.put(body_key(meta.hash), body)
    await state.cell.put(body_meta_key(meta.hash), JSON.stringify({ created: meta.created }))
    state.bodies.add(meta.hash)
    state.bodyTimes.set(meta.hash, meta.created)
  }
  await state.cell.put(object_key(id), JSON.stringify(meta))
  state.records.set(id, meta)
  if (previous !== undefined) await release_body(state, previous.hash)
  await trim(state)
  await state.cell.commit()
  return { ...meta }
}

async function get(state, query) {
  const record = newest(matching(state, query).filter((entry) => !is_expired(entry)))
  if (record === null) return null
  const body = await state.cell.get(body_key(record.hash)).catch(not_found)
  if (body == null) return null
  return { ...record, body: to_bytes(body) }
}

async function read_body(state, hash) {
  const body = await state.cell.get(body_key(String(hash))).catch(not_found)
  return body == null ? null : to_bytes(body)
}

async function remove_records(state, records) {
  await drop_records(state, records)
  await state.cell.commit()
  return records.length
}

const oldest_first = (left, right) => left.created - right.created

const trim = async (state) => {
  const excess = state.records.size - state.limit
  if (excess <= 0) return
  const stale = [...state.records.values()].sort(oldest_first).slice(0, excess)
  await drop_records(state, stale)
}

async function drop_records(state, records) {
  const hashes = new Set(records.map((record) => record.hash))
  for (const record of records) {
    state.records.delete(route_id(record))
    await state.cell.delete(object_key(route_id(record)))
  }
  for (const hash of hashes) await release_body(state, hash)
}

async function remove_one(state, query) {
  const removed = await remove_records(state, matching(state, query))
  return { removed }
}

const tag_of = (query) => (typeof query === 'string' ? query : query?.tag)

async function purge(state, query) {
  const tag = tag_of(query)
  if (tag == null) return { removed: 0 }
  const targets = [...state.records.values()].filter((record) => record.tag === String(tag))
  return { removed: await remove_records(state, targets) }
}

function list(state) {
  const newest_first = (left, right) => right.created - left.created
  return [...state.records.values()].sort(newest_first).map((record) => ({ ...record }))
}

async function gc_objects(state, options = {}) {
  const now = options.now == null ? Date.now() : Number(options.now)
  const stale = [...state.records.values()].filter((record) => record.temporary || is_expired(record, now))
  return remove_records(state, stale)
}

async function reclaim(state, options = {}) {
  const ttl = options.ttl == null ? DEFAULT_ORPHAN_TTL : Number(options.ttl)
  if (!Number.isFinite(ttl) || ttl <= 0) return { removed: 0 }
  const now = options.now == null ? Date.now() : Number(options.now)
  const referenced = new Set([...state.records.values()].map((record) => record.hash))
  const rows = await state.cell.scan(BODY_PREFIX).catch(as_empty)
  let removed = 0
  for (const [key] of rows) {
    const hash = DECODER.decode(key).slice(BODY_PREFIX.length)
    if (referenced.has(hash)) continue
    const created = state.bodyTimes.get(hash)
    if (created == null || created + ttl * 1000 > now) continue
    await state.cell.delete(body_key(hash))
    await state.cell.delete(body_meta_key(hash))
    state.bodies.delete(hash)
    state.bodyTimes.delete(hash)
    removed += 1
  }
  if (removed > 0) await state.cell.commit()
  return { removed }
}

export async function openObjects(options = {}) {
  const cell =
    options.cell ??
    (await cells.open({
      class: 'apps',
      id: options.name ?? 'objects',
      memory: options.memory === true,
    }))
  const limit = record_limit(options.maxRecords)
  const state = { cell, records: new Map(), bodies: new Set(), bodyTimes: new Map(), limit }
  await load(state)
  return {
    records: state.records,
    bodies: state.bodies,
    load: () => load(state),
    put: (record) => put(state, record),
    get: (query) => get(state, query),
    body: (hash) => read_body(state, hash),
    delete: (query) => remove_one(state, query),
    purge: (query) => purge(state, query),
    list: () => list(state),
    gc: (gc_options) => gc_objects(state, gc_options),
    reclaim: (reclaim_options) => reclaim(state, reclaim_options),
  }
}
