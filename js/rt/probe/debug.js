import { upgrade } from '../net/socket.js'
import { bridge } from './bridge.js'
import { incision, text } from './envelope.js'

const unavailable = () => text('no live inspector: enable diagnostics on the node\n', 501)
const expected_upgrade = () => text('expected a websocket upgrade\n', 400)

/**
 * Expose a CDP session on the live runtime through a temporary WebSocket route.
 *
 * `inspect.open(app)` returns the session for the node runtime or for the
 * worker that is currently serving `app`. No runtime is started, restarted or
 * replaced; the session is dropped when the socket closes or the TTL elapses.
 */
export function debug(options = {}) {
  const { inspect = null, app = null } = options
  const route = (request) => {
    if (typeof inspect?.open !== 'function') return unavailable()
    const socket = upgrade(request)
    if (socket === null) return expected_upgrade()
    const session = inspect.open(app)
    const close = () => session.close()
    socket.ready.then(() => bridge(socket, session)).catch(close)
    return socket.response
  }
  return incision({ ...options, once: false, prefix: '/_debug', route })
}
