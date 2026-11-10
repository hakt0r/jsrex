// rt:apps WebSocket seam — move an upgraded connection to the app's worker.
//
// The gateway accepts and answers the HTTP Upgrade in its own isolate, then
// hands the live socket to the worker over the state plane. The worker's
// `serve({ adoptTls })` yields it to the app's exported `websocket(socket)`.
// A handoff is refused while the 101 response is still on the wire, so retry
// until the transport has flushed it.

import { upgrade } from '../net/socket.js'

const FIRST_DELAY_MS = 50
const RETRY_MS = 10
const RETRY_LIMIT = 200

const the_error = (error) => error

const try_handoff = (request, channel, attempt) => {
  const server = request._server()
  if (server == null || attempt >= RETRY_LIMIT) {
    if (attempt >= RETRY_LIMIT) console.error('rt:apps: websocket handoff gave up')
    return
  }
  try {
    server.passConnection(request.connId, channel)
  } catch (error) {
    setTimeout(() => try_handoff(request, channel, attempt + 1), RETRY_MS)
  }
}

/**
 * Answer a WebSocket upgrade for a bundle that exports `websocket`, or return
 * null for an ordinary request (and for bundles without a socket handler).
 */
export const adopt_websocket = (request, entry) => {
  if ((request.headers.get('upgrade') ?? '').toLowerCase() !== 'websocket') return null
  if (entry.websocket !== true) return null
  const socket = upgrade(request)
  if (socket === null) return null
  const channel = `${entry.channel}-ws`
  socket.ready
    .then(() => setTimeout(() => try_handoff(request, channel, 0), FIRST_DELAY_MS))
    .catch(the_error)
  return socket.response
}
