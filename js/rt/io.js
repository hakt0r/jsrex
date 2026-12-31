// rt:io — the filesystem & environment surface (contracts.md §2, §3).
//
//   import { readFile, writeFile, stat, readDir, mkdir, rename, remove, env, fileSignal, envSignal } from 'rt:io'
//
// Engine-free: this module owns no native handles. The *only* way it reaches
// native code is `core.op(name, ...args)` (CONTRACTS §3). Every op name below
// is owned by the Rust `rt-io` crate (`crates/rt-io/src/lib.rs`); `rt-core`
// registers them with the engine, and this file just names and shapes them.
//
// Plain ESM: no TypeScript, no build step, no Node.
//
// Reactive resources (`fileSignal`, `envSignal`) return a real `rt:signals`
// signal. Native changes are pushed as cell updates and applied once per tick
// inside `batch()` (CONTRACTS §4); the signal is refreshed by the runtime's
// drain, never by a per-event callback.
//
// `readFile` and `stat` consult the compiled-in asset table before the disk;
// `readDir` has no listing op, so it stays disk-only.

import { computed, signal } from './signals.js'
import { trackInScope } from './async/scope.js'

// Op names this module owns (frozen; keep in sync with `rt-io`'s `ops`).
export const OP = Object.freeze({
  OPEN: 'op_io_open',
  READ: 'op_io_read',
  WRITE: 'op_io_write',
  STAT: 'op_io_stat',
  READ_DIR: 'op_io_read_dir',
  READ_FILE: 'op_io_read_file',
  WRITE_FILE: 'op_io_write_file',
  FILE_SIGNAL: 'op_io_file_signal',
  ENV_SIGNAL: 'op_io_env_signal',
  MKDIR: 'op_io_mkdir',
  CHMOD: 'op_io_chmod',
  RENAME: 'op_io_rename',
  APPEND_FILE: 'op_io_append_file',
  REMOVE: 'op_io_remove',
  ENV: 'op_io_env',
  WRITE_FD: 'op_io_write_fd',
  CLOSE_FD: 'op_io_close_fd',
  DUP_FD: 'op_io_dup_fd',
  TRACE: 'op_io_trace_enabled',
})

// Track C's signal-layer ops, which the reactive resources build on.
const SIG = Object.freeze({
  CELL_READ: 'op_sig_cell_read',
  WATCH: 'op_sig_watch',
  UNWATCH: 'op_os_unwatch',
})

const ASSET_READ = 'op_core_asset_read'

// The single JS↔native bridge. `core` is injected by rt-core.
function op(name, ...args) {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(
      `rt:io: "${name}" needs the jsrex runtime (core.op is unavailable). ` +
        'This module only runs inside jsrex; Deno is an interim test host for pure JS.',
    )
  }
  return core.op(name, ...args)
}

function toBytes(value) {
  if (value instanceof Uint8Array) return value
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  if (Array.isArray(value)) return Uint8Array.from(value)
  throw new TypeError('rt:io: expected bytes from the runtime')
}

/**
 * Materialize a native result as bytes.
 *
 * A zero-copy result arrives as a `BufRef` (`{ arena, offset, len }`); we ask
 * rt-core for a `Uint8Array` **view** over the arena `ArrayBuffer` — no copy
 * (CONTRACTS §7). A host without views (the Deno smoke mock) returns a plain
 * `Uint8Array`, handled by `toBytes`.
 */
function bytesOf(result) {
  const core = globalThis.core
  if (
    result &&
    typeof result === 'object' &&
    typeof result.arena === 'number' &&
    core &&
    typeof core.view === 'function'
  ) {
    return core.view(result, true)
  }
  return toBytes(result)
}

// The asset table is optional: an interim host (or a path on disk) has no entry,
// so a failed lookup falls back to the real filesystem.
function assetBytes(path) {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') return null
  return core.op(ASSET_READ, path)
}

function embeddedStat(bytes) {
  return {
    size: bytes.byteLength,
    blocks: 0,
    blockSize: 0,
    mode: 0o100644,
    nlink: 1,
    uid: 0,
    gid: 0,
    ino: 0,
    is_file: true,
    is_dir: false,
    is_symlink: false,
    mtime: 0,
    atime: 0,
  }
}

const diskRead = async (path) => bytesOf(await op(OP.READ_FILE, path))

/**
 * Read an entire file.
 *
 * Resolves to a `Uint8Array` **view** over an arena (no copy; release it with
 * `core.release(view)`, or let GC), or a string when `opts.encoding` is set (any
 * `TextDecoder` label, e.g. `'utf8'`).
 */
export async function readFile(path, opts = {}) {
  const embedded = await assetBytes(path)
  const bytes = embedded == null ? await diskRead(path) : bytesOf(embedded)
  if (!opts.encoding) return bytes
  const text = new TextDecoder(opts.encoding).decode(bytes)
  if (typeof bytes.release === 'function') bytes.release()
  return text
}

export async function writeFile(path, data) {
  const bytes = typeof data === 'string' ? new TextEncoder().encode(data) : toBytes(data)
  await op(OP.WRITE_FILE, path, bytes)
}

export async function stat(path) {
  const embedded = assetBytes(path)
  return embedded == null ? op(OP.STAT, path) : embeddedStat(toBytes(embedded))
}

export function readDir(path) {
  return op(OP.READ_DIR, path)
}

export async function mkdir(path) {
  await op(OP.MKDIR, path)
}

export async function chmod(path, mode) {
  await op(OP.CHMOD, path, mode)
}

export async function rename(from, to) {
  await op(OP.RENAME, from, to)
}

export async function appendFile(path, data) {
  const bytes = typeof data === 'string' ? new TextEncoder().encode(data) : toBytes(data)
  await op(OP.APPEND_FILE, path, bytes)
}

export async function remove(path, options = {}) {
  await op(OP.REMOVE, path, Boolean(options.recursive))
}

export function env(key) {
  return op(OP.ENV, key)
}

/** Write all of `data` to an inherited raw descriptor; resolves the byte count. */
export async function writeFd(fd, data) {
  const bytes = typeof data === 'string' ? new TextEncoder().encode(data) : toBytes(data)
  return op(OP.WRITE_FD, Number(fd), bytes)
}

/** Close an inherited raw descriptor. */
export function closeFd(fd) {
  return op(OP.CLOSE_FD, Number(fd))
}

/** Duplicate an inherited raw descriptor with close-on-exec. */
export function dupFd(fd) {
  return op(OP.DUP_FD, Number(fd))
}

// Verbose tracing is toggled by SIGUSR1/SIGUSR2; every trace site checks this
// first, so a quiet process pays one op call per site at most.
export function tracing() {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') return false
  return core.op(OP.TRACE) === true
}

/**
 * Bind one native cell to a `rt:signals` signal.
 *
 * `op_sig_watch(cell, sig)` registers interest; each tick the runtime drains
 * the update batch and, inside one `batch()`, stores the cell's new value into
 * `sig` (CONTRACTS §4). The initial value is read once, on creation.
 */
function bindCell(cell) {
  const sig = signal(op(SIG.CELL_READ, cell))
  Object.defineProperty(sig, 'cellId', { value: cell, enumerable: false })
  op(SIG.WATCH, cell, sig)
  sig.dispose = () => op(SIG.UNWATCH, cell)
  trackInScope(sig.dispose)
  return sig
}

/**
 * Watch a file. Returns a signal whose `.value` is the file's contents
 * (`Uint8Array`, or `null` while the file is missing). Re-reads and re-emits on
 * change; several events within a tick coalesce into a single update.
 *
 * The value is a borrowed view over the watch's arena: it stays valid until the
 * next change overwrites that slot. Call `sig.value.retain()` to make the one
 * permitted copy before holding it across a change. Call `sig.dispose()` (or
 * let the enclosing `scope` end) to stop watching.
 *
 * With `opts.encoding`, returns a lazy `computed` that decodes to a string.
 */
export function fileSignal(path, opts = {}) {
  const sig = bindCell(op(OP.FILE_SIGNAL, path, opts))
  if (!opts.encoding) return sig
  const decoder = new TextDecoder(opts.encoding)
  const decoded = computed(() => {
    const v = sig.value
    return v == null ? null : decoder.decode(toBytes(v))
  })
  Object.defineProperty(decoded, 'cellId', { value: sig.cellId, enumerable: false })
  decoded.dispose = sig.dispose
  return decoded
}

export function envSignal(key) {
  return bindCell(op(OP.ENV_SIGNAL, key))
}
