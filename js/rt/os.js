// rt:os — OS time, processes, signals and runtime metrics (contracts.md §3).
//
//   import { timeSignal, procSignal, onSignal, metrics, args, which, PATH } from 'rt:os'
//
//   const cp = PATH.cp
//   await cp('src/', 'dst/').output()
//
// Every export is a thin shell over `core.op(name, ...args)`; this file reaches
// native code no other way. It never sees an fd, pointer or native handle: the
// native side (rt-os, Track F) allocates a *cell* per watcher and pushes
// `(cell, version)` updates into the per-thread buffer. `op_sig_drain` hands
// those to the runtime once per tick, which applies them inside a single
// `batch()` and, for each tagged signal below, writes the cell's current value
// onto `.value`.
//
// The tag is the whole coupling: a signal returned here is an ordinary
// `@preact/signals-core` signal carrying a non-enumerable `cellId` that the
// runtime binds to its native cell. Nothing else about signals changes.

import { signal } from './signals.js'
import { trackInScope } from './async/scope.js'
import { Command } from './process.js'
import { env } from './io.js'
import { reasonError } from './async/abort.js'

const noop = () => {}

// Frozen native op names (contracts.md §2); mirrored from rt-os::ops. Kept in
// one place so a rename in Rust is a one-line change here.
export const ops = {
  TIME_SIGNAL: 'op_os_time_signal',
  PROC_SIGNAL: 'op_os_proc_signal',
  ON_SIGNAL: 'op_os_on_signal',
  METRICS: 'op_os_metrics',
  UNWATCH: 'op_os_unwatch',
  ARGS: 'op_os_args',
  EXPECT_BLOCK: 'op_os_expect_block',
  EXIT: 'op_os_exit',
  EXEC: 'op_os_exec',
  WHICH: 'op_os_which',
}

/** Terminate the process after the host's own cleanup has run. */
export const exit = (code = 0) => op(ops.EXIT, Math.trunc(Number(code) || 0))

/**
 * Replace this process image with `program`, keeping the pid and every open
 * descriptor. Returns only on failure, as an error value.
 */
export const exec = (program, args = []) => op(ops.EXEC, String(program), args.map(String))

/**
 * Declare that this thread is about to block in a synchronous native call (an
 * FFI `poll(2)`, say) for up to `ms`. The watchdog charges that window against
 * the last heartbeat, so a declared park is not reported as a stalled loop.
 */
export const expect_block = (ms) => {
  const value = Math.max(0, Math.min(0xffffffff, Math.round(Number(ms) || 0)))
  if (value > 0) op(ops.EXPECT_BLOCK, value)
}

export const SIG = {
  SIGHUP: 1,
  SIGINT: 2,
  SIGQUIT: 3,
  SIGTERM: 15,
  SIGUSR1: 10,
  SIGUSR2: 12,
  SIGRTMIN: 34,
}

export const FD = Object.freeze({
  READABLE: 1, PRIORITY: 2, WRITABLE: 4, ERROR: 8, HANGUP: 16, INVALID: 32, PEER_HANGUP: 0x2000,
})

const RING = { WAIT_FD: 'op_ring_wait_fd', TIMEOUT: 'op_ring_timeout', CANCEL: 'op_ring_cancel' }

/** The `core.op` bridge; the only door to native code. */
function core() {
  const c = globalThis.core
  if (!c || typeof c.op !== 'function') {
    throw new Error('rt:os: the runtime bridge (core.op) is not available')
  }
  return c
}

function op(name, ...args) {
  return core().op(name, ...args)
}

/**
 * Wrap a native cell id in a signal the runtime will keep in sync.
 *
 * Reads the cell's current value once (a cheap numeric read) and registers
 * interest through `op_sig_watch`, exactly like `rt:io`'s `bindCell`. That is
 * what lets the runtime's per-tick drain write the cell's new value onto
 * `.value` inside a single `batch()` (`contracts.md` §4). Both calls are guarded
 * so the surface still constructs under a host without a native bridge.
 */
function bind(cellId, initialValue) {
  let value = initialValue
  try {
    const current = op('op_sig_cell_read', cellId)
    if (current !== undefined && !Number.isNaN(current)) value = current
  } catch (error) {
    noop()
  }

  const s = signal(value)
  Object.defineProperty(s, 'cellId', { value: cellId, enumerable: false })

  // Pure-JS binding (the runtime intercepts `op_sig_watch`); registers the
  // cell -> signal map entry the per-tick `__applyBatch` uses.
  try {
    op('op_sig_watch', cellId, s)
  } catch (error) {
    noop()
  }

  s.dispose = () => op(ops.UNWATCH, cellId)
  trackInScope(s.dispose)

  return s
}

/**
 * A signal that ticks every `ms` milliseconds.
 *
 * `value` is a `u64` count of ticks fired so far. Built on the native
 * `TimerSource`, so it costs no reactor slot.
 */
export function timeSignal(ms) {
  return bind(op(ops.TIME_SIGNAL, ms), 0)
}

export function procSignal(pid) {
  return bind(op(ops.PROC_SIGNAL, pid), null)
}

/**
 * A signal that fires each time OS signal `signo` is delivered (see `SIG`).
 *
 * `value` is a `u64` count of deliveries. The runtime installs one process-wide
 * handler per signal (no thread mask), so a process-directed signal reaches the
 * loop whichever thread the kernel picks.
 */
export function onSignal(signo) {
  return bind(op(ops.ON_SIGNAL, signo), 0)
}

const watch_cell = (cell, on_value) =>
  op('op_sig_watch', cell, on_value && { set value(value) { on_value(value) } })

const unwatch_cell = (cell) => watch_cell(cell, null)

/** Wait for readiness on a raw fd via io_uring POLL_ADD; resolves to revents. */
export async function waitFd(fd, events = FD.READABLE, options = {}) {
  const signal = options?.signal ?? null
  if (signal?.aborted) throw reasonError(signal)
  const ms = Math.max(0, Math.ceil(Number(options?.timeout) || 0))
  const [wait_id, wait_cell_id] = op(RING.WAIT_FD, Number(fd), Number(events), false)
  return new Promise((resolve, reject) => {
    let done = false
    let timer = null
    const finish = (settle, value) => {
      if (done) return
      done = true
      signal?.removeEventListener('abort', on_abort)
      unwatch_cell(wait_cell_id)
      if (timer) {
        unwatch_cell(timer[1])
        op(RING.CANCEL, timer[0])
        timer = null
      }
      settle(value)
    }
    const on_abort = () => {
      op(RING.CANCEL, wait_id)
      finish(reject, reasonError(signal))
    }
    const on_wait = (value) => {
      if (value < 0) {
        const errno = -value
        finish(reject, Object.assign(new Error(`rt:os: waitFd(${fd}) failed with errno ${errno}`), { errno }))
      } else finish(resolve, value)
    }
    watch_cell(wait_cell_id, on_wait)
    if (ms > 0 && Number.isFinite(ms)) {
      timer = op(RING.TIMEOUT, ms)
      watch_cell(timer[1], () => {
        const fired = timer
        timer = null
        if (fired) unwatch_cell(fired[1])
        op(RING.CANCEL, wait_id)
        finish(reject, Object.assign(new Error(`rt:os: waitFd timed out after ${ms} ms`), {
          name: 'TimeoutError', code: 'ETIMEDOUT',
        }))
      })
    }
    if (signal) signal.addEventListener('abort', on_abort, { once: true })
  })
}

export function metrics() {
  const c = op(ops.METRICS)
  return {
    connectionCount: bind(c.connections ?? c.connectionCount, 0),
    inFlightOps: bind(c.in_flight_ops ?? c.inFlightOps, 0),
    cellCount: bind(c.cells ?? c.cellCount, 0),
    tickCount: bind(c.ticks ?? c.tickCount, 0),
  }
}

export const args = () => op(ops.ARGS)

/**
 * Declare that this loop iteration will block the thread for up to `ms` inside a
 * synchronous call (an FFI `poll(2)`, say). The watchdog tolerates exactly that
 * long and still reports a block that overruns the declaration.
 */
export const expectBlock = (ms) => op(ops.EXPECT_BLOCK, Math.max(0, Math.floor(ms)))

export function unwatch(target) {
  const watchable = target && (typeof target === 'object' || typeof target === 'function')
  const cell = watchable ? target.cellId : target
  return op(ops.UNWATCH, cell)
}

/** Resolve `name` to an executable on `PATH`; `null` when no entry is executable. */
export function which(name) {
  return op(ops.WHICH, String(name)) ?? null
}

/**
 * A command waiting for its arguments: `PATH.cp('src/', 'dst/')` returns the
 * [`Command`] it builds. `with` binds `Command` options (cwd, env, stdio, …).
 */
export class LatentCommand {
  get program() {
    return this._program
  }

  get options() {
    return this._options
  }

  /** The resolved executable, or the bare program name when `PATH` has no match. */
  get path() {
    return which(this.program) ?? this.program
  }

  with(options) {
    return latent(this.program, { ...this.options, ...options })
  }
}

Object.setPrototypeOf(LatentCommand.prototype, Function.prototype)

const has_own = (target, prop) => Object.prototype.hasOwnProperty.call(target, prop)

const is_options = (value) =>
  value !== null && typeof value === 'object' && !Array.isArray(value) && !(value instanceof Uint8Array)

const latent = (program, options = {}) => {
  const call = (...args) => command(call, args)
  call._program = program
  call._options = options
  Object.setPrototypeOf(call, LatentCommand.prototype)
  return call
}

function command(target, args) {
  const [first, ...rest] = args
  if (is_options(first)) {
    return new Command(target.path, { ...target.options, ...first, args: rest.map(String) })
  }
  return new Command(target.path, { ...target.options, args: args.map(String) })
}

const path_string = () => {
  try {
    return env('PATH') ?? ''
  } catch {
    return ''
  }
}

function path_commands(value) {
  const cache = new Map()
  const command_for = (name) => {
    if (!cache.has(name)) cache.set(name, latent(name))
    return cache.get(name)
  }

  const target = new String(value)
  const primitive = () => value
  Object.defineProperties(target, {
    toString: { value: primitive },
    valueOf: { value: primitive },
    toJSON: { value: primitive },
    [Symbol.toPrimitive]: { value: primitive },
  })

  return new Proxy(target, {
    get(target, prop) {
      if (prop === 'then') return undefined
      if (typeof prop === 'string' && !(prop in target)) return command_for(prop)
      const value = Reflect.get(target, prop, target)
      if (typeof value !== 'function' || has_own(target, prop)) return value
      return value.bind(target)
    },
  })
}

/**
 * The process `PATH`, also a namespace of latent commands: `PATH.cp` resolves
 * to `cp` on `PATH` each time it is called, so a command runs from the
 * environment current at invocation time.
 */
export const PATH = path_commands(path_string())
