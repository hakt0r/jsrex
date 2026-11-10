// rt:net dispatch — the rt-core integration seam for one server's drained batch.

import { batch } from '../signals.js'
import { coreBridge } from './bridge.js'
import { Request } from './request.js'
import { Response } from './response.js'
import { servers } from './servers.js'

/**
 * rt-core integration seam: apply one tick's drained batch for a server and
 * return the responses to serialize. Called at most once per tick, inside a
 * single `batch()` — the batch-per-drain rule (contracts.md §4).
 *
 * @param {number} serverId
 * @param {{ connections?: number, requests?: Array<object> }} drained
 * @returns {Array<object>} response descriptors
 */
export function __dispatch(serverId, drained = {}) {
  const entry = servers.get(serverId)
  if (!entry) throw new Error(`rt:net: unknown server ${serverId}`)
  const descriptors = []
  batch(() => {
    if (typeof drained.connections === 'number') {
      entry.connectionCount.value = drained.connections
    }
    for (const raw of drained.requests ?? []) {
      // The body is a `BufRef` into the receive arena on the hot path — alias it
      // as a borrowed view (no copy); it is valid for this tick (CONTRACTS §7).
      const body =
        raw.bodyRef && coreBridge() && typeof coreBridge().view === 'function'
          ? coreBridge().view(raw.bodyRef, false)
          : raw.body ?? raw.bodyBytes ?? null
      const request = Request.fromNative(
        raw.url ?? raw.target ?? '/',
        raw.method ?? 'GET',
        raw.headers ?? '',
        body,
        raw.conn ?? 0,
        serverId,
        entry,
        raw.trailers ?? '',
        raw.bodyStream ?? null,
        'net',
      )
      const response = entry.handler(request)
      if (!(response instanceof Response)) {
        throw new TypeError('rt:net: a handler must return a Response')
      }
      const descriptor = response.toDescriptor(serverId, 'net', raw.conn ?? 0)
      descriptor.requestStream = raw.bodyStream ?? null
      descriptor.conn = raw.conn ?? 0
      descriptors.push(descriptor)
    }
  })
  return descriptors
}
