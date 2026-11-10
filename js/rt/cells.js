// rt:cells — durable cells (Track S).
//
//   import { cells } from 'rt:cells'
//
//   const space = await cells.open({ class: 'space', id: 'acme' })
//   await space.put('story:home', value)
//   await space.commit()
//
// Writes are buffered until `commit`, reads see uncommitted writes, and one
// commit appends one log record and yields one delta to every watcher
// (CONTRACTS §4). Keys and values are opaque bytes; the helpers here accept a
// string (UTF-8) or a `Uint8Array` and always return bytes.

import { signal } from './signals.js'

const op = (name, ...args) => globalThis.core.op(name, ...args)

const encoder = new TextEncoder()
const decoder = new TextDecoder()

const to_bytes = (value) => {
  if (typeof value === 'string') return encoder.encode(value)
  if (value instanceof Uint8Array) return value
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  return new Uint8Array(0)
}

const noop = () => {}
const the_error = (error) => error
const release = (watch) => Promise.resolve().then(() => op('op_cell_unwatch', watch)).catch(noop)
const SNAPSHOT_MAGIC = encoder.encode('JSEXSNAP')
const is_snapshot = (bytes) =>
  bytes.length >= SNAPSHOT_MAGIC.length &&
  SNAPSHOT_MAGIC.every((byte, index) => bytes[index] === byte)

const as_open_args = (options = {}) => [
  String(options.class),
  String(options.id),
  Boolean(options.memory),
  Boolean(options.fenced),
  options.engine === 'sql' ? 'sql' : 'kv',
  Boolean(options.exclusive),
]

const as_lease_args = (owner, ttl) => [String(owner), Number(ttl) || 0]
const as_lease_id = (lease) => [String(lease.owner), BigInt(lease.epoch)]

const encode_param = (value) => {
  if (value === null || value === undefined) return null
  if (typeof value === 'boolean') return value ? 1 : 0
  if (typeof value === 'number' || typeof value === 'string') return value
  if (typeof value === 'bigint') return Number(value)
  if (value instanceof Uint8Array) return Array.from(value)
  if (ArrayBuffer.isView(value)) return Array.from(to_bytes(value))
  if (value instanceof ArrayBuffer) return Array.from(new Uint8Array(value))
  return String(value)
}

const as_statement = (statement) => ({
  sql: String(statement.sql),
  params: (statement.params ?? []).map(encode_param),
})

const as_migration = (migration) => ({
  version: Number(migration.version),
  sql: String(migration.sql),
})

const decode_value = (value) => (Array.isArray(value) ? Uint8Array.from(value) : value)
const decode_next = (next) => (next == null ? null : to_bytes(next))
const decode_rows = (rows) => ({
  columns: rows.columns,
  rows: rows.rows.map((row) => row.map(decode_value)),
  truncated: Boolean(rows.truncated),
})

const stat = async (cell_class, id) => op('op_cell_stat', String(cell_class), String(id))

const as_history_args = (from, limit) => [BigInt(from || 0), Math.min(1000, Math.max(1, Number(limit) || 100))]

const decode_history_op = (entry) =>
  entry.deleted
    ? { key: decoder.decode(to_bytes(entry.key)), deleted: true }
    : { key: decoder.decode(to_bytes(entry.key)), size: entry.size }

const decode_history = (reply) => ({
  commits: reply.commits.map((commit) => ({
    seq: commit.seq,
    cv: commit.cv,
    ops: commit.ops.map(decode_history_op),
  })),
  floor: reply.floor,
  seq: reply.seq,
})

export class Cell {
  #handle
  #engine
  #owner = ''
  #epoch = 0
  #closed = false
  #migrations = []

  constructor(handle, seq = 0, cv = 0, epoch = 0, engine = 'kv', migrations = []) {
    this.#handle = handle
    this.#engine = engine
    this.#epoch = epoch
    this.#migrations = migrations
    this.cv = signal(cv)
    this.seq = seq
  }

  get engine() {
    return this.#engine
  }

  get epoch() {
    return this.#epoch
  }

  async lease({ owner, ttl }) {
    const lease = await op('op_cell_lease', this.#handle, ...as_lease_args(owner, ttl))
    this.#track(lease)
    await this.applyMigrations()
    return lease
  }

  async applyMigrations() {
    const pending = this.#migrations
    if (this.#engine !== 'sql' || pending.length === 0) return
    this.#migrations = []
    await this.migrate(pending)
  }

  async migrate(migrations = [], options = {}) {
    if (this.#engine !== 'sql') throw new Error('rt:cells: cell is not a SQL cell')
    const encoded = migrations.map(as_migration)
    const reply = await op('op_cell_sql_migrate', this.#handle, this.#owner, BigInt(this.#epoch), encoded)
    this.seq = reply.seq
    this.cv.value = reply.cv
    if (options.peer) await options.peer.flush(reply.seq)
    return reply.version
  }

  async batch(statements = [], options = {}) {
    if (this.#engine !== 'sql') throw new Error('rt:cells: cell is not a SQL cell')
    const encoded = statements.map(as_statement)
    const commit = await op('op_cell_sql_batch', this.#handle, this.#owner, BigInt(this.#epoch), encoded)
    this.seq = commit.seq
    this.cv.value = commit.cv
    if (options.peer) await options.peer.flush(commit.seq)
    return commit
  }

  async query(sql, params = [], options = {}) {
    if (this.#engine !== 'sql') throw new Error('rt:cells: cell is not a SQL cell')
    const limit = Number(options.limit) || 0
    const rows = await op(
      'op_cell_sql_query',
      this.#handle,
      String(sql),
      params.map(encode_param),
      Boolean(options.readOnly),
      limit,
    )
    return decode_rows(rows)
  }

  async renew(lease) {
    const [owner, epoch] = as_lease_id(lease)
    const renewed = await op('op_cell_renew', this.#handle, owner, epoch, Number(lease.ttl) || 0)
    return this.#track(renewed)
  }

  async release(lease) {
    const [owner, epoch] = as_lease_id(lease)
    const counters = await op('op_cell_release', this.#handle, owner, epoch)
    if (this.#owner === owner) this.#owner = ''
    this.seq = counters.seq
    this.cv.value = counters.cv
  }

  async owner() {
    return op('op_cell_owner', this.#handle)
  }

  async quarantine(peerSeq = 0) {
    return op('op_cell_quarantine', this.#handle, BigInt(peerSeq))
  }

  async quarantined() {
    return op('op_cell_quarantined', this.#handle)
  }

  #adopt(epoch) {
    if (epoch === undefined || epoch === this.#epoch) return
    this.#epoch = epoch
    this.#owner = ''
  }

  #track(lease) {
    this.#owner = String(lease.owner)
    this.#epoch = lease.epoch
    if (lease.seq !== undefined) this.seq = lease.seq
    if (lease.cv !== undefined) this.cv.value = lease.cv
    return lease
  }

  async get(key) {
    return op('op_cell_get', this.#handle, to_bytes(key))
  }

  async put(key, value) {
    await op('op_cell_put', this.#handle, to_bytes(key), to_bytes(value))
  }

  async put_if(key, value, lease) {
    const [owner, epoch] = as_lease_id(lease)
    await op('op_cell_put_if', this.#handle, owner, epoch, to_bytes(key), to_bytes(value))
  }

  async delete(key) {
    await op('op_cell_delete', this.#handle, to_bytes(key))
  }

  async delete_if(key, lease) {
    const [owner, epoch] = as_lease_id(lease)
    await op('op_cell_delete_if', this.#handle, owner, epoch, to_bytes(key))
  }

  async scan(prefix = '') {
    return op('op_cell_scan', this.#handle, to_bytes(prefix))
  }

  async scanPage(prefix = '', after = null, limit = 100) {
    const encoded = after == null ? null : to_bytes(after)
    const page = await op('op_cell_scan_page', this.#handle, to_bytes(prefix), encoded, Number(limit) || 0)
    return { rows: page.rows, next: decode_next(page.next) }
  }

  async history(from = 0, limit = 100) {
    const reply = await op('op_cell_history', this.#handle, ...as_history_args(from, limit))
    return decode_history(reply)
  }

  async commit(options = {}) {
    const owner = options.owner ?? this.#owner ?? ''
    const epoch = options.epoch ?? this.#epoch
    const commit = await op('op_cell_commit', this.#handle, String(owner), BigInt(epoch))
    this.seq = commit.seq
    this.cv.value = commit.cv
    if (options.peer) await options.peer.flush(commit.seq)
    return commit
  }

  async export(fromSeq = 0) {
    return op('op_cell_export', this.#handle, BigInt(fromSeq))
  }

  async exportSnapshot() {
    return op('op_cell_export_snapshot', this.#handle)
  }

  async apply(segment) {
    const bytes = to_bytes(segment instanceof Uint8Array ? segment : segment.bytes)
    if (is_snapshot(bytes)) return this.applySnapshot(bytes)
    const applied = await op('op_cell_apply', this.#handle, bytes)
    this.seq = applied.seq
    this.cv.value = applied.cv
    this.#adopt(applied.epoch)
    return applied
  }

  async applyFile(path) {
    const applied = await op('op_cell_apply_path', this.#handle, String(path))
    this.seq = applied.seq
    this.cv.value = applied.cv
    this.#adopt(applied.epoch)
    return applied
  }

  async applySnapshot(bytes) {
    const applied = await op('op_cell_apply_snapshot', this.#handle, to_bytes(bytes))
    this.seq = applied.seq
    this.cv.value = applied.cv
    this.#adopt(applied.epoch)
    return applied
  }

  async replaceSnapshot(bytes, expectSeq) {
    const applied = await op('op_cell_replace_snapshot', this.#handle, to_bytes(bytes), BigInt(expectSeq))
    this.seq = applied.seq
    this.cv.value = applied.cv
    this.#adopt(applied.epoch)
    return applied
  }

  async snapshot() {
    return op('op_cell_snapshot', this.#handle)
  }

  async evict() {
    this.#closed = true
    return op('op_cell_evict', this.#handle)
  }

  async close() {
    this.#closed = true
    return op('op_cell_close', this.#handle)
  }

  async *watch(prefix = '', options = {}) {
    const signal = options.signal
    const watch = await op('op_cell_watch', this.#handle, to_bytes(prefix))
    const on_abort = () => release(watch)
    signal?.addEventListener('abort', on_abort, { once: true })
    let cursor = this.seq
    try {
      while (!this.#closed && !signal?.aborted) {
        const next = await op('op_cell_next', watch, BigInt(cursor)).catch(the_error)
        if (next instanceof Error) {
          if (this.#closed || signal?.aborted) break
          throw next
        }
        cursor = next.cursor
        this.seq = next.cursor
        this.cv.value = next.cv
        if (next.gap) {
          yield { gap: true, from: next.gap.from, to: next.gap.to, cv: next.cv }
          continue
        }
        if (next.delta) yield next.delta
      }
    } finally {
      signal?.removeEventListener('abort', on_abort)
      await release(watch)
    }
  }
}

export const cells = {
  async open(options) {
    const [cell_class, id, memory, fenced, engine, exclusive] = as_open_args(options)
    const opened = await op('op_cell_open', cell_class, id, memory, fenced, engine, exclusive)
    const cell = new Cell(opened.handle, opened.seq, opened.cv, opened.epoch, engine, options.migrations ?? [])
    if (!fenced) await cell.applyMigrations()
    return cell
  },
  stat,
  async list() {
    return op('op_cell_list')
  },
  async destroy(cell_class, id) {
    return op('op_cell_destroy', String(cell_class), String(id))
  },
  async restore(token) {
    return op('op_cell_restore', String(token))
  },
  async trash() {
    return op('op_cell_trash')
  },
  async purge(options = {}) {
    return op('op_cell_purge', String(options.token ?? ''), Number(options.before) || 0)
  },
}

export { createReplicaReceiver, createReplicator } from './cells/replicate.js'
export { httpReplicator, replicaHandler } from './cells/http.js'
