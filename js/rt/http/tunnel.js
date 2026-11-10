// rt:http tunnel — splice an HTTP/1.1 Upgrade to a plain TCP upstream.

import { Response } from '../net/response.js'

/**
 * Answer the request's `Upgrade` with `101 Switching Protocols` and splice the
 * connection's decrypted bytes to `target` (`host:port`) for the life of the
 * connection. Return the result from the handler; the connection is no longer
 * HTTP after this point.
 */
export function tunnel(request, target) {
  const protocol = request.headers.get('upgrade')
  if (protocol == null || protocol === '') {
    throw new TypeError('rt:http: tunnel(request, target): the request has no Upgrade header')
  }
  const response = new Response(null, { status: 101 })
  response.tunnelSocket = { target: String(target) }
  return response
}
