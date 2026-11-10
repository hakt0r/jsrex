import { cells as default_cells } from '../cells.js'
import { createCellLocks } from './lock.js'

const STATE_ID = 'state'
const LOCK_CLASS = 'deploy-guard-locks'
const DEFAULT_TTL = 900_000
const DECODER = new TextDecoder()
const FNV_64_OFFSET = 0xcbf29ce484222325n
const FNV_64_PRIME = 0x100000001b3n
const UINT_64 = 0xffffffffffffffffn

const noop = () => {}

const is_expired = (value, now) =>
  Number.isFinite(value?.expiresAt) && value.expiresAt > 0 && value.expiresAt <= now

const positive = (value, fallback) => (Number.isFinite(value) && value > 0 ? value : fallback)

export function createCellGuardStore(options = {}) {
  const { cells = default_cells, class: cell_class = 'deploy-guard', ttl = DEFAULT_TTL } = options
  const lifetime = positive(ttl, DEFAULT_TTL)
  const owned = options.locks == null
  const locks = options.locks ?? createCellLocks({ cells, class: LOCK_CLASS })
  const state = { cell: null, opening: null }
  const open = () => open_cell(state, cells, cell_class)
  return {
    get: (key) => open().then((cell) => read_entry(cell, key)),
    set: (key, value, ttlMs) => open().then((cell) => write_entry(cell, key, value, ttlMs, lifetime)),
    delete: (key) => open().then((cell) => delete_entry(cell, key)),
    scan: (prefix = '') => open().then((cell) => scan_keys(cell, prefix)),
    sweep: (sweep_options = {}) => open().then((cell) => sweep_entries(cell, sweep_options)),
    lock: (key, task) => locks.run(lock_id(key), task),
    close: () => close_all(state, locks, owned),
  }
}

const lock_id = (key) => {
  const text = String(key)
  let value = FNV_64_OFFSET
  for (let index = 0; index < text.length; index += 1) {
    value ^= BigInt(text.charCodeAt(index))
    value = (value * FNV_64_PRIME) & UINT_64
  }
  return value.toString(16).padStart(16, '0')
}

const open_cell = (state, cells, cell_class) => {
  if (state.cell !== null) return Promise.resolve(state.cell)
  if (state.opening === null) {
    state.opening = cells.open({ class: cell_class, id: STATE_ID }).then(remember(state), forget(state))
  }
  return state.opening
}

const remember = (state) => (cell) => {
  state.cell = cell
  return cell
}

const forget = (state) => (error) => {
  state.opening = null
  return Promise.reject(error)
}

const read_entry = async (cell, key) => {
  const raw = await cell.get(key)
  if (raw == null) return null
  const text = DECODER.decode(raw)
  if (!is_expired(JSON.parse(text), Date.now())) return text
  await delete_entry(cell, key)
  return null
}

const write_entry = async (cell, key, value, ttlMs, lifetime) => {
  const record = typeof value === 'string' ? JSON.parse(value) : value
  const text = JSON.stringify({ ...record, expiresAt: expiry_for(record, ttlMs, lifetime) })
  await cell.put(key, text)
  await cell.commit()
}

const expiry_for = (record, ttlMs, lifetime) => {
  if (Number.isFinite(record?.expiresAt)) return record.expiresAt
  if (ttlMs === 0) return 0
  return Date.now() + positive(ttlMs, lifetime)
}

const delete_entry = async (cell, key) => {
  await cell.delete(key)
  await cell.commit()
}

const scan_keys = async (cell, prefix) => {
  const rows = await cell.scan(prefix)
  return rows.map(([key]) => DECODER.decode(key))
}

const sweep_entries = async (cell, options) => {
  const now = Number.isFinite(options.now) ? options.now : Date.now()
  const rows = await cell.scan(options.prefix ?? '')
  let removed = 0
  for (const [key, raw] of rows) {
    if (!is_expired(JSON.parse(DECODER.decode(raw)), now)) continue
    await cell.delete(key)
    removed += 1
  }
  if (removed > 0) await cell.commit()
  return { removed }
}

const close_all = (state, locks, owned) => {
  const closing = [close_cell(state)]
  if (owned) closing.push(locks.close())
  return Promise.all(closing).then(noop)
}

const close_cell = (state) => {
  if (state.cell === null) return Promise.resolve()
  const cell = state.cell
  state.cell = null
  state.opening = null
  return cell.close()
}
