import { initial, step } from './replicate-core.js'

const DEFAULT_INTERVAL = 50
const CLOSED = 'rt:cells: replicator closed'
const as_target = (cell, target) => Number(target ?? cell.seq) || 0
const is_retryable = (error) => Boolean(error && error.retryable)

export function createReplicator({ cell, send, from, interval = DEFAULT_INTERVAL }) {
  const waiters = new Set()
  let state = initial(Number(from ?? cell.seq) || 0)
  let timer = null
  let retry = null

  function dispatch(event) {
    const [next, effects] = step(state, event)
    state = next
    for (const effect of effects) run(effect)
    if (state.closed) stop()
  }

  function run(effect) {
    if (effect.type === 'export') return pull(effect.from)
    if (effect.type === 'snapshot') return pull_snapshot()
    if (effect.type === 'send') return ship(effect.bytes, state.pending?.seq)
    if (effect.type === 'settle') return settle(effect.cursor)
    if (effect.type === 'reject') return reject_all(effect.error)
    if (effect.type === 'retry') return later(effect.delay)
  }

  function pull(from) {
    Promise.resolve()
      .then(() => cell.export(from))
      .then(
        (segment) => dispatch({ type: 'exported', segment }),
        (error) => dispatch({ type: 'failed', error, retryable: true }),
      )
  }

  function pull_snapshot() {
    Promise.resolve()
      .then(() => cell.exportSnapshot())
      .then(
        (snapshot) => dispatch({ type: 'snapshot', snapshot }),
        (error) => dispatch({ type: 'failed', error, retryable: true }),
      )
  }

  function ship(bytes, seq) {
    Promise.resolve()
      .then(() => send(bytes, seq))
      .then(
        () => dispatch({ type: 'acked' }),
        (error) =>
          dispatch({
            type: 'failed',
            error,
            retryable: is_retryable(error),
            final: error?.final === true,
          }),
      )
  }

  function settle(cursor) {
    for (const waiter of [...waiters]) {
      if (cursor < waiter.target) continue
      waiters.delete(waiter)
      waiter.resolve(cursor)
    }
  }

  function reject_all(error) {
    for (const waiter of [...waiters]) {
      waiters.delete(waiter)
      waiter.reject(error)
    }
  }

  function later(delay) {
    if (retry !== null) clearTimeout(retry)
    retry = setTimeout(() => {
      retry = null
      dispatch({ type: 'tick' })
    }, Math.max(0, Number(delay) || 0))
  }

  function poll() {
    if (state.closed) return stop()
    const seq = Number(cell.seq) || 0
    if (seq > state.cursor) return dispatch({ type: 'flush', target: seq })
    dispatch({ type: 'tick' })
  }

  function stop() {
    if (timer !== null) clearInterval(timer)
    timer = null
    if (retry !== null) clearTimeout(retry)
    retry = null
  }

  function flush(target) {
    if (state.closed) return Promise.reject(new Error(CLOSED))
    const want = as_target(cell, target)
    if (state.cursor >= want) return Promise.resolve(state.cursor)
    const { promise, resolve, reject } = Promise.withResolvers()
    waiters.add({ target: want, resolve, reject })
    dispatch({ type: 'flush', target: want })
    return promise
  }

  function close() {
    if (state.closed) return
    dispatch({ type: 'close' })
    stop()
  }

  timer = setInterval(poll, interval)

  return {
    get cursor() {
      return state.cursor
    },
    flush,
    close,
  }
}

export const createReplicaReceiver = ({ cell }) => async (segment) => cell.apply(segment)
