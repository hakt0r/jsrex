// rt:os raw-fd readiness — waitFd for one fd and waitAny for many, both over
// io_uring POLL_ADD through the frozen op_ring_wait_fd/set.

import { reasonError } from '../async/abort.js'

export const FD = Object.freeze({
  READABLE: 1,
  PRIORITY: 2,
  WRITABLE: 4,
  ERROR: 8,
  HANGUP: 16,
  INVALID: 32,
  PEER_HANGUP: 0x2000,
})

const RING = { WAIT_FD: 'op_ring_wait_fd', TIMEOUT: 'op_ring_timeout', CANCEL: 'op_ring_cancel' }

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

const watch_cell = (cell, on_value) =>
  op('op_sig_watch', cell, on_value && { set value(value) { on_value(value) } })

const unwatch_cell = (cell) => watch_cell(cell, null)

const timeout_ms = (options) => {
  const value = options?.timeout
  if (value === undefined || value === null) return null
  return Math.max(0, Math.ceil(Number(value) || 0))
}

const wait_error = (message, extra = {}) => Object.assign(new Error(message), extra)

/** Wait for readiness on one raw fd via io_uring POLL_ADD; resolves to revents. */
export async function waitFd(fd, events = FD.READABLE, options = {}) {
  const signal = options?.signal ?? null
  if (signal?.aborted) throw reasonError(signal)
  const ms = timeout_ms(options) ?? 0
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
        finish(reject, wait_error(`rt:os: waitFd(${fd}) failed with errno ${errno}`, { errno }))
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
        finish(reject, wait_error(`rt:os: waitFd timed out after ${ms} ms`, {
          name: 'TimeoutError', code: 'ETIMEDOUT',
        }))
      })
    }
    if (signal) signal.addEventListener('abort', on_abort, { once: true })
  })
}

const normalize = (fds) => {
  if (!Array.isArray(fds)) return []
  return fds.map((item) => {
    if (item !== null && typeof item === 'object') {
      return {
        fd: Number(item.fd),
        events: item.events === undefined ? FD.READABLE : Number(item.events),
      }
    }
    return { fd: Number(item), events: FD.READABLE }
  })
}

/**
 * Wait for readiness on several raw fds concurrently. Resolves to the ready
 * subset as `[{ fd, events }]`, or `[]` when `timeout` elapses. `timeout: 0`
 * checks without waiting. `signal` aborts and cancels every pending wait.
 */
export async function waitAny(fds, options = {}) {
  const entries = normalize(fds)
  const signal = options?.signal ?? null
  if (signal?.aborted) throw reasonError(signal)
  const has_timeout = options?.timeout !== undefined && options?.timeout !== null
  const ms = has_timeout ? timeout_ms(options) : null

  const waits = entries.map((entry, index) => {
    const [op_id, cell_id] = op(RING.WAIT_FD, entry.fd, entry.events, false)
    return { index, op_id, cell_id }
  })
  if (waits.length === 0 && !has_timeout) return []
  let timer = null
  if (has_timeout) timer = op(RING.TIMEOUT, ms)

  return new Promise((resolve, reject) => {
    const results = new Map()
    let failure = null
    let timed_out = false
    let done = false
    let scheduled = false

    const cleanup = () => {
      signal?.removeEventListener('abort', on_abort)
      for (const wait of waits) {
        unwatch_cell(wait.cell_id)
        op(RING.CANCEL, wait.op_id)
      }
      if (timer !== null) {
        unwatch_cell(timer[1])
        op(RING.CANCEL, timer[0])
        timer = null
      }
    }

    const finish = (settle, value) => {
      if (done) return
      done = true
      cleanup()
      settle(value)
    }

    const flush = () => {
      scheduled = false
      if (done) return
      if (failure !== null) {
        const { index, errno } = failure
        finish(reject, wait_error(`rt:os: waitAny(${entries[index].fd}) failed with errno ${errno}`, { errno }))
        return
      }
      if (results.size > 0) {
        const ready = []
        for (let index = 0; index < entries.length; index++) {
          if (results.has(index)) {
            ready.push({ fd: entries[index].fd, events: results.get(index) })
          }
        }
        finish(resolve, ready)
        return
      }
      if (timed_out) finish(resolve, [])
    }

    const schedule = () => {
      if (scheduled || done) return
      scheduled = true
      Promise.resolve().then(flush)
    }

    const on_abort = () => finish(reject, reasonError(signal))

    for (const wait of waits) {
      watch_cell(wait.cell_id, (value) => {
        if (done) return
        if (value < 0) {
          if (failure === null) failure = { index: wait.index, errno: -value }
        } else results.set(wait.index, value)
        schedule()
      })
    }
    if (timer !== null) {
      watch_cell(timer[1], () => {
        timed_out = true
        schedule()
      })
    }
    if (signal) signal.addEventListener('abort', on_abort, { once: true })
  })
}
