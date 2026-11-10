import { cells as default_cells } from '../cells.js'
import { validate_graph } from './schema.js'

const REVISION_KEY = 'meta:revision'
const DECODER = new TextDecoder()
const ENCODER = new TextEncoder()

const noop = () => {}

const to_text = (value) => {
  if (value == null) return ''
  if (typeof value === 'string') return value
  return DECODER.decode(value)
}

const key_of = (record) => `${record?.kind ?? ''}:${record?.name ?? ''}`

const is_record_key = (key) => key !== REVISION_KEY && key.includes(':')

const by_key = (left, right) => {
  const a = key_of(left)
  const b = key_of(right)
  return a < b ? -1 : a > b ? 1 : 0
}

const sort_records = (records) => [...records].sort(by_key)

const upsert = (records, record) => sort_records([...records.filter((entry) => key_of(entry) !== key_of(record)), record])

const stamp = () => new Date().toISOString()

const is_object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)

export function createStore({ cell, memory = false, name = 'main' } = {}) {
  const backing = cell ?? memory_cell()
  const state = { records: [], revision: 0, loaded: false, loading: null, seq: null }
  let tail = Promise.resolve()
  const load = () => ensure(state, backing)
  const serialize = (task) => {
    const result = tail.then(task, task)
    tail = result.then(noop, noop)
    return result
  }
  const write = (task) => serialize(() => load().then(task))
  const list = () => load().then(() => [...state.records])
  const get = (kind, name) => load().then(() => find(state.records, kind, name))
  const put = (record, options = {}) => write(() => put_record(backing, state, record, options))
  const remove = (kind, name, options = {}) => write(() => remove_record(backing, state, kind, name, options))
  const replace = (records, options = {}) => write(() => replace_records(backing, state, records, options))
  const revision = () => load().then(() => state.revision)
  const close = () => Promise.resolve().then(() => backing.close()).then(noop)
  return { load, list, get, put, remove, replace, revision, close }
}

export async function openStore(options = {}) {
  const { memory = false, name = 'main' } = options
  const cell = await default_cells.open({ class: 'cloud', id: name, memory })
  return createStore({ cell, memory, name })
}

export const memoryStore = () => createStore({ cell: memory_cell() })

const find = (records, kind, name) => records.find((record) => record?.kind === kind && record?.name === name) ?? null

const is_stale = (options, revision) => Number.isInteger(options.ifRevision) && options.ifRevision !== revision

const stamp_or_import = (updated) => (is_object(updated) ? updated : { at: stamp(), by: 'import' })

const imported_record = (record) => ({
  kind: record?.kind,
  name: record?.name,
  revision: Number.isInteger(record?.revision) ? record.revision : 0,
  pinned: record?.pinned === true,
  updated: stamp_or_import(record?.updated),
  spec: record?.spec,
  ...(record?.source === undefined ? {} : { source: record.source }),
})

const stored_record = (record, revision) => ({
  kind: record?.kind,
  name: record?.name,
  revision,
  pinned: record?.pinned === true,
  updated: { at: stamp(), by: record?.updated?.by ?? 'cloud' },
  spec: record?.spec,
  ...(record?.source === undefined ? {} : { source: record.source }),
})

const put_record = async (cell, state, record, options) => {
  if (is_stale(options, state.revision)) return { ok: false, stale: true, revision: state.revision }
  const revision = state.revision + 1
  const stored = stored_record(record, revision)
  const candidate = upsert(state.records, stored)
  const result = validate_graph(candidate)
  if (result.ok === false) return result
  await persist(cell, [{ key: key_of(stored), value: JSON.stringify(stored) }], revision)
  state.records = candidate
  state.revision = revision
  state.seq = cell_seq(cell)
  return stored
}

const remove_record = async (cell, state, kind, name, options) => {
  if (is_stale(options, state.revision)) return { ok: false, stale: true, revision: state.revision }
  const key = `${kind}:${name}`
  if (!state.records.some((record) => key_of(record) === key)) return { ok: false, missing: true }
  const revision = state.revision + 1
  await persist(cell, [], revision, [key])
  state.records = state.records.filter((record) => key_of(record) !== key)
  state.revision = revision
  state.seq = cell_seq(cell)
  return { ok: true, revision }
}

const replace_records = async (cell, state, records, options) => {
  if (is_stale(options, state.revision)) return { ok: false, stale: true, revision: state.revision }
  if (!Array.isArray(records)) return { ok: false, errors: [{ record: '?', path: '', message: 'records must be an array' }] }
  const prepared = records.map(imported_record)
  const result = validate_graph(prepared)
  if (result.ok === false) return result
  const revision = Math.max(state.revision + 1, ...prepared.map((record) => record.revision))
  const deletes = state.records.map(key_of)
  const writes = prepared.map((record) => ({ key: key_of(record), value: JSON.stringify(record) }))
  await persist(cell, writes, revision, deletes)
  state.records = sort_records(prepared)
  state.revision = revision
  state.seq = cell_seq(cell)
  return { ok: true, revision, records: state.records }
}

const persist = async (cell, writes, revision, deletes = []) => {
  for (const key of deletes) await cell.delete(key)
  for (const write of writes) await cell.put(write.key, write.value)
  await cell.put(REVISION_KEY, String(revision))
  await cell.commit()
}

const cell_seq = (cell) => (typeof cell.seq === 'function' ? cell.seq() : null)

const ensure = (state, cell) => {
  const seq = cell_seq(cell)
  if (state.loaded && (seq === null || state.seq === seq)) return Promise.resolve(state)
  if (state.loading === null) state.loading = load_state(cell, state, seq).catch(forget(state))
  return state.loading
}

const forget = (state) => (error) => {
  state.loading = null
  return Promise.reject(error)
}

const load_state = (cell, state, seq = cell_seq(cell)) =>
  cell.scan('').then((rows) => {
    state.revision = revision_of(rows)
    state.records = sort_records(read_records(rows))
    state.seq = seq
    state.loaded = true
    state.loading = null
  })

const read_records = (rows) =>
  rows.flatMap(([key, value]) => (is_record_key(to_text(key)) ? parse_record(to_text(value)) : []))

const parse_record = (text) => {
  const record = parse_json(text)
  return record === null ? [] : [record]
}

const parse_json = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

const revision_of = (rows) => {
  const row = rows.find(([key]) => to_text(key) === REVISION_KEY)
  return row === undefined ? 0 : read_revision(to_text(row[1]))
}

const read_revision = (text) => {
  const value = Number.parseInt(text, 10)
  return Number.isInteger(value) && value >= 0 ? value : 0
}

const memory_cell = () => {
  const data = new Map()
  return {
    get: (key) => Promise.resolve(data.get(to_text(key)) ?? null),
    put: (key, value) => {
      data.set(to_text(key), ENCODER.encode(to_text(value)))
      return Promise.resolve()
    },
    delete: (key) => {
      data.delete(to_text(key))
      return Promise.resolve()
    },
    scan: (prefix = '') =>
      Promise.resolve(
        [...data.entries()]
          .filter(([key]) => key.startsWith(to_text(prefix)))
          .map(([key, value]) => [ENCODER.encode(key), value]),
      ),
    commit: () => Promise.resolve({ seq: data.size, cv: data.size }),
    close: () => Promise.resolve(),
  }
}

