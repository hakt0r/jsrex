// rt:net request forwarding — adopt requests another runtime forwarded.

import { OPS, native } from './bridge.js'
import { Request } from './request.js'
import { Response } from './response.js'
import { Headers } from './headers.js'
import { bodyToBytes } from './body.js'

const the_error = (e) => e


const call = (name, ...args) => Promise.resolve().then(() => native(name, ...args)).catch(the_error)

const to_request = (raw) =>
  Request.fromNative(raw.url, raw.method, raw.headers, raw.body ?? null, 0, 0, null, raw.trailers ?? '')

const to_reply = async (response) => {
  if (response instanceof Response) {
    if (response.bodyFile) {
      return { status: response.status, headers: response.headers.toBlob(), body: null, bodyFile: response.bodyFile }
    }
    return { status: response.status, headers: response.headers.toBlob(), body: await response.bytes() }
  }
  const headers = response?.headers instanceof Headers ? response.headers : new Headers(response?.headers)
  return { status: response?.status ?? 200, headers: headers.toBlob(), body: bodyToBytes(response?.body) }
}

const respond = async (id, response) => {
  const reply = await to_reply(response).catch(the_error)
  if (reply instanceof Error) return reply
  return call(OPS.requestRespond, id, reply.status, reply.headers, reply.body, reply.bodyFile ?? null)
}

const to_call = (raw) => ({
  request: to_request(raw),
  respond: (response) => respond(raw.id, response),
})

/**
 * Adopt requests forwarded to `channel`, yielding `{ request, respond }`.
 *
 * The queue is polled on a `setTimeout(0)` chain (the same tick pattern as the
 * `BroadcastChannel` bus), so there is no busy loop and no native wake path.
 * Iteration ends when `options.signal` aborts; a `respond` after the sender's
 * `forward` has returned resolves to an `Error` instead of throwing.
 */
export async function* adoptRequests(channel, options = {}) {
  const name = String(channel)
  const signal = options.signal
  while (!signal?.aborted) {
    const calls = await call(OPS.requestTake, name)
    if (calls instanceof Error) return
    if (calls.length > 0) {
      while (calls.length) yield to_call(calls.shift())
      continue
    }
    const waited = await call(OPS.requestWait, name)
    if (waited instanceof Error) return
  }
}
