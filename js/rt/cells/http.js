// HTTP shipper and receiver for cell replication segments.
//
//   serve({}, router.post('/_cells', replicaHandler({ cell: peer, token })))
//   const replicator = httpReplicator({ cell: source, url, token })
//
// The body is the opaque segment (or snapshot) encoding from rt-cells; the
// receiver acknowledges with the applied `{ seq, cv, applied }`.

import { Response } from '../net/response.js'
import { delay_for } from './replicate-core.js'
import { createReplicator } from './replicate.js'

const SEGMENT_TYPE = 'application/x-jsrex-segment'
const DEFAULT_PATH = '/_cells'
const DEFAULT_RETRY = { attempts: 5, baseMs: 100, maxMs: 5000 }
const RETRY_STATUSES = new Set([429, 500, 502, 503, 504])
const CONFLICT = /gap|stale snapshot|epoch floor/
const CLOSED = 'rt:cells: replicator closed'

const encoder = new TextEncoder()
const the_error = (error) => error
const as_empty = () => ''

export function httpReplicator({ cell, url, path = DEFAULT_PATH, token, from = 0, retry = {} }) {
  const target = endpoint(url, path)
  const policy = as_policy(retry)
  const controller = new AbortController()
  let closed = false

  const context = {
    target,
    token,
    policy,
    signal: controller.signal,
    is_closed: () => closed,
  }
  const send = (bytes, seq) => post_with_retry(context, bytes, seq)
  const replica = createReplicator({ cell, from, send })

  return {
    get cursor() {
      return replica.cursor
    },
    flush: (seq) => replica.flush(seq),
    close() {
      if (closed) return
      closed = true
      controller.abort()
      replica.close()
    },
  }
}

export function replicaHandler({ cell, token }) {
  return async (request) => {
    if (!authorized(request.headers.get('authorization'), token)) return json_error(401, 'unauthorized')
    if (String(request.method).toUpperCase() !== 'POST') return json_error(405, 'method not allowed')
    const bytes = await request.bytes().catch(the_error)
    if (bytes instanceof Error) return json_error(400, bytes.message)
    const applied = await cell.apply(bytes).catch(the_error)
    if (applied instanceof Error) return json_error(status_for(applied), applied.message)
    return Response.json({ seq: applied.seq, cv: applied.cv, applied: applied.applied })
  }
}

const post_with_retry = async (context, bytes, expected) => {
  let attempt = 1
  for (;;) {
    if (context.is_closed()) throw new Error(CLOSED)
    const result = await post_once(context, bytes, expected)
    if (!result.retry) {
      if (result.error) throw result.error
      return result.body
    }
    if (attempt >= context.policy.attempts) {
      result.error.retryable = true
      result.error.final = true
      throw result.error
    }
    await sleep(delay_for(attempt, context.policy, Math.random()), context.signal)
    attempt += 1
  }
}

const post_once = async (context, bytes, expected) => {
  const headers = { 'content-type': SEGMENT_TYPE }
  if (context.token != null) headers.authorization = `Bearer ${context.token}`
  const response = await fetch(context.target, {
    method: 'POST',
    headers,
    body: bytes,
    signal: context.signal,
  }).catch(the_error)
  if (response instanceof Error) return { retry: true, error: response }
  const text = await response.text().catch(as_empty)
  if (!response.ok) {
    const error = new Error(`rt:cells: replica rejected segment (${response.status}): ${text}`)
    return { retry: RETRY_STATUSES.has(response.status), error }
  }
  const ack = parse_ack(text)
  const diverged = ack !== null && Number.isFinite(expected) && ack.seq !== expected
  if (!diverged) return { retry: false, body: ack }
  const ahead = ack.seq > expected
  const error = new Error(
    `rt:cells: replica ${ahead ? 'is ahead of' : 'fell behind'} the segment (expected seq ${expected}, got ${ack.seq})`,
  )
  error.retryable = !ahead
  error.final = true
  return { retry: false, error }
}

const parse_ack = (text) => {
  try {
    const value = JSON.parse(text)
    return value && typeof value === 'object' && Number.isFinite(value.seq) ? value : null
  } catch {
    return null
  }
}

const status_for = (error) => (CONFLICT.test(error.message) ? 409 : 400)

const json_error = (status, message) => Response.json({ error: message }, { status })

const authorized = (header, token) => {
  if (token == null) return true
  return typeof header === 'string' && constant_time_equal(header, `Bearer ${token}`)
}

const constant_time_equal = (left, right) => {
  const a = encoder.encode(left)
  const b = encoder.encode(right)
  if (a.length !== b.length) return false
  let difference = 0
  for (let index = 0; index < a.length; index += 1) difference |= a[index] ^ b[index]
  return difference === 0
}

const as_policy = (retry) => ({ ...DEFAULT_RETRY, ...retry })

const sleep = (ms, signal) => {
  const { promise, resolve } = Promise.withResolvers()
  const timer = setTimeout(resolve, ms)
  const wake = () => {
    clearTimeout(timer)
    resolve()
  }
  signal?.addEventListener('abort', wake, { once: true })
  return promise.finally(() => signal?.removeEventListener('abort', wake))
}

const endpoint = (url, path) => {
  const base = String(url).replace(/\/+$/, '')
  const suffix = String(path).startsWith('/') ? String(path) : `/${path}`
  return `${base}${suffix}`
}
