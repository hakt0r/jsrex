// jsrex WebSocket echo server (cleartext) for the protocol benchmark.
//
//   BENCH_PORT=18082 jsrex run benches/compare/ws-jsrex.mjs
import { serve, upgrade, Response } from 'rt:std'
import { env } from 'rt:io'

const BODY = 'hello world\n'
const PORT = Number(env('BENCH_PORT') ?? 18082)

const the_error = (error) => error
const noop = () => {}

const echo = async (socket) => {
  for await (const frame of socket.frames()) {
    const sent = await socket.send(frame.data).catch(the_error)
    if (sent instanceof Error) return
  }
}

const server = serve({ host: '127.0.0.1', port: PORT, backlog: 1024 }, (request) => {
  const socket = upgrade(request)
  if (!socket) return new Response(BODY, { headers: { 'content-type': 'text/plain' } })
  echo(socket).catch(noop)
  return socket.response
})

console.log('listening:' + server.port)
