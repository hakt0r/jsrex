import { serve as servePlain } from '../net/server.js'
import { serve as serveTls } from '../http/serve.js'
import { adoptRequests } from '../net/forward.js'
import { Response } from '../net/response.js'
import { parentPort } from '../workers.js'
import { staticHandler } from './static.js'

const MAX_INFLIGHT = 64

const message_of = (error) => (error instanceof Error ? error.message : String(error))
const handler_error = (error) => Response.text(message_of(error), { status: 500 })
const socket_error = (error) => console.error('rt:apps: websocket handler failed:', message_of(error))
const the_error = (error) => error
const noop = () => {}

const run_socket = (handler, socket) =>
  Promise.resolve()
    .then(() => handler(socket))
    .catch(socket_error)

const pump = async (server, handler) => {
  for await (const socket of server.adopted()) run_socket(handler, socket)
}

// A plaintext deploy node hands over on the rt-net plane; a TLS node on the
// rt-http plane. Both servers bind no listener, so starting both just waits on
// whichever plane the gateway uses.
const adopt_sockets = (handler, channel) =>
  Promise.all([
    pump(servePlain({ adopt: channel }, () => null), handler),
    pump(serveTls({ adoptTls: channel }, () => null), handler),
  ])

const choose_handler = (app) => {
  if (typeof app.fetch === 'function') return app.fetch
  if (typeof app.default?.fetch === 'function') return app.default.fetch
  if (typeof app.default === 'function') return app.default
  return null
}

const call_handler = (handler, request) => Promise.resolve().then(() => handler(request)).catch(handler_error)

const run_one = async (handler, { request, respond }) => {
  const response = await call_handler(handler, request)
  await respond(response).catch(the_error)
}

export async function runApp(appModule, meta) {
  const handler = choose_handler(appModule ?? {}) ?? staticHandler(meta.dir)
  const socket_handler = typeof appModule?.websocket === 'function' ? appModule.websocket : null
  globalThis.__jsrexPin?.()
  const tasks = new Set()
  try {
    if (socket_handler !== null) adopt_sockets(socket_handler, `${meta.channel}-ws`).catch(socket_error)
    parentPort.postMessage({ ready: true, dir: meta.dir, host: meta.host, websocket: socket_handler !== null })
    // A slow handler (an LLM upstream, a large upload) must not block the rest
    // of this worker's traffic. Keep a bounded window of adopted requests.
    for await (const item of adoptRequests(meta.channel)) {
      const task = run_one(handler, item).catch(noop).finally(() => tasks.delete(task))
      tasks.add(task)
      if (tasks.size >= MAX_INFLIGHT) await Promise.race(tasks)
    }
    await Promise.allSettled(tasks)
  } finally {
    globalThis.__jsrexUnpin?.()
  }
}
