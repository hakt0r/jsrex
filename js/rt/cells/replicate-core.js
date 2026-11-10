const CLOSED = 'rt:cells: replicator closed'
const DEFAULT_RETRY = { baseMs: 100, maxMs: 5000 }
const HALF = 0.5

export const initial = (cursor = 0) => ({
  cursor: Number(cursor) || 0,
  phase: 'idle',
  target: null,
  attempts: 0,
  closed: false,
  error: null,
})

export const step = (state, event) => {
  if (state.closed) return [state, []]
  const reduce = REDUCERS[event.type]
  return reduce ? reduce(state, event) : [state, []]
}

export const delay_for = (attempt, policy = DEFAULT_RETRY, random = HALF) => {
  const ceiling = Math.min(policy.maxMs, policy.baseMs * 2 ** (as_attempt(attempt) - 1))
  return Math.floor(ceiling / 2 + random * (ceiling / 2))
}

const as_attempt = (attempt) => Math.max(1, Number(attempt) || 1)
const as_error = (error) => (error instanceof Error ? error : new Error(String(error)))
const has_bytes = (bytes) => Boolean(bytes && bytes.length)
const begin_export = (state) => ({ ...state, phase: 'exporting' })
const export_effect = (state) => ({ type: 'export', from: state.cursor })
const rejects = (state, error) => (state.target === null ? [] : [{ type: 'reject', error }])

const close_with = (state, error) => ({
  ...state,
  phase: 'idle',
  target: null,
  pending: null,
  closed: true,
  error,
})

function on_flush(state, event) {
  const want = Number(event.target) || 0
  if (want <= state.cursor) return [state, []]
  const target = Math.max(state.target ?? 0, want)
  const next = { ...state, target }
  if (state.phase !== 'idle') return [next, []]
  return [begin_export(next), [export_effect(next)]]
}

function on_tick(state) {
  if (state.phase === 'waiting') return [begin_export(state), [export_effect(state)]]
  if (state.phase !== 'idle') return [state, []]
  if (state.target === null || state.cursor >= state.target) return [state, []]
  return [begin_export(state), [export_effect(state)]]
}

function on_exported(state, event) {
  const segment = event.segment ?? {}
  if (segment.snapshotRequired) return [{ ...state, phase: 'exporting' }, [{ type: 'snapshot' }]]
  const seq = Number(segment.seq) || 0
  if (seq <= state.cursor || !has_bytes(segment.bytes)) return [{ ...state, phase: 'idle' }, []]
  return [{ ...state, phase: 'sending', pending: { seq } }, [{ type: 'send', bytes: segment.bytes }]]
}

function on_snapshot(state, event) {
  const snapshot = event.snapshot ?? {}
  const seq = Number(snapshot.seq) || 0
  return [{ ...state, phase: 'sending', pending: { seq } }, [{ type: 'send', bytes: snapshot.bytes }]]
}

function on_acked(state) {
  if (!state.pending) return [state, []]
  const cursor = Number(state.pending.seq) || 0
  if (cursor <= state.cursor) return [{ ...state, phase: 'idle', pending: null }, []]
  const target = state.target !== null && cursor >= state.target ? null : state.target
  const next = { ...state, cursor, phase: 'idle', attempts: 0, pending: null, target }
  return [next, [{ type: 'settle', cursor }]]
}

function on_failed(state, event) {
  const error = as_error(event.error)
  if (!event.retryable) return [close_with(state, error), [{ type: 'reject', error }]]
  const attempts = state.attempts + 1
  const next = { ...state, phase: 'waiting', attempts, pending: null }
  const retry = { type: 'retry', delay: delay_for(attempts) }
  if (!event.final) return [next, [retry]]
  return [{ ...next, target: null }, [...rejects(state, error), retry]]
}

function on_close(state) {
  const error = new Error(CLOSED)
  return [close_with(state, error), rejects(state, error)]
}

const REDUCERS = {
  flush: on_flush,
  tick: on_tick,
  exported: on_exported,
  snapshot: on_snapshot,
  acked: on_acked,
  failed: on_failed,
  close: on_close,
}
