import { cells as default_cells } from '../cells.js'

const noop = () => {}

const BUSY_CODES = new Set(['AlreadyExists', 'already_exists', 'Busy', 'busy', 'EBUSY'])
const BUSY_MESSAGE = /already has a live lease|already exists|busy/i

const is_backend = (value) => value != null && typeof value.run === 'function'

const backend_of = (input) => (is_backend(input) ? input : input?.backend)

const normalize = (host) => String(host).trim().toLowerCase()

const random_id = (host) => {
  if (typeof globalThis.crypto?.randomUUID === 'function') return globalThis.crypto.randomUUID()
  return `${host}:${Math.random().toString(36).slice(2)}`
}

const owner_of = (host, base) => (base ? `${base}:${random_id(host)}` : random_id(host))

const is_busy = (error) => BUSY_CODES.has(error?.code) || BUSY_MESSAGE.test(error?.message ?? '')

const lock_timeout = (host) => new Error(`rt:deploy: lock timeout for ${host}`)

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

export function createHostLocks(backend = null) {
  const fenced = backend_of(backend)
  if (is_backend(fenced)) return fenced
  const tails = new Map()
  const run = (host, task) => {
    const key = normalize(host)
    const previous = tails.get(key) ?? Promise.resolve()
    const result = previous.then(task, task)
    const tail = result.then(noop, noop)
    tails.set(key, tail)
    tail.then(() => release(tails, key, tail))
    return result
  }
  return { run }
}

export function createCellLocks(options = {}) {
  const { cells = default_cells, class: cell_class = 'locks' } = options
  const handles = new Map()
  const timers = new Set()
  const run = (host, task) => {
    const key = normalize(host)
    return handle_of(handles, cells, cell_class, key).then((cell) => run_leased(cell, key, task, options, timers))
  }
  const close = () => {
    const opened = [...handles.values()]
    handles.clear()
    for (const timer of timers) clearInterval(timer)
    timers.clear()
    return Promise.all(opened.map((opening) => opening.then(close_cell, noop))).then(noop)
  }
  return { run, close }
}

const release = (tails, key, tail) => {
  if (tails.get(key) === tail) tails.delete(key)
}

const handle_of = (handles, cells, cell_class, host) => {
  const cached = handles.get(host)
  if (cached) return cached
  const opening = cells.open({ class: cell_class, id: host }).catch(forget_open(handles, host))
  handles.set(host, opening)
  return opening
}

const forget_open = (handles, host) => (error) => {
  handles.delete(host)
  throw error
}

const run_leased = (cell, host, task, options, timers) => {
  const owner = owner_of(host, options.owner)
  const deadline = Date.now() + (options.wait ?? 10_000)
  return acquire(cell, host, owner, deadline, options).then((lease) =>
    execute(cell, lease, task, timers, options.ttl ?? 60_000)
  )
}

const acquire = (cell, host, owner, deadline, options) =>
  cell.lease({ owner, ttl: options.ttl ?? 60_000 }).then(
    (lease) => lease,
    (error) => retry_or_fail(cell, host, owner, deadline, options, error)
  )

const retry_or_fail = (cell, host, owner, deadline, options, error) => {
  if (!is_busy(error)) return Promise.reject(error)
  if (Date.now() >= deadline) return Promise.reject(lock_timeout(host))
  return sleep(options.retry ?? 25).then(() => acquire(cell, host, owner, deadline, options))
}

const execute = (cell, lease, task, timers, ttl) => {
  const fence = { lease, timer: null, error: null, timers }
  fence.timer = setInterval(() => renew(cell, fence), renew_delay(ttl))
  fence.timer?.unref?.()
  timers.add(fence.timer)
  return Promise.resolve().then(task).then(
    (value) => settle(cell, fence, null, value),
    (error) => settle(cell, fence, error, undefined)
  )
}

const renew = (cell, fence) =>
  cell.renew(fence.lease).then(
    (lease) => {
      fence.lease = lease
    },
    (error) => {
      fence.error = error
      stop_timer(fence)
    }
  )

const settle = (cell, fence, error, value) => {
  stop_timer(fence)
  return cell.release(fence.lease).then(
    () => outcome(fence, error, value),
    (release_error) => Promise.reject(settle_error(fence, error, release_error))
  )
}

const outcome = (fence, error, value) => {
  const failure = fence.error ?? error
  return failure === null || failure === undefined ? Promise.resolve(value) : Promise.reject(failure)
}

const settle_error = (fence, error, release_error) => fence.error ?? error ?? release_error

const stop_timer = (fence) => {
  if (fence.timer === null) return
  clearInterval(fence.timer)
  fence.timers.delete(fence.timer)
  fence.timer = null
}

const renew_delay = (ttl) => Math.max(1, Math.floor(ttl / 3))

const close_cell = (cell) => cell.close()
