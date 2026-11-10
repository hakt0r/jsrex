// jsrex WebSocket-over-TLS echo server for the protocol benchmark.
//
//   BENCH_PORT=18444 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     jsrex run benches/compare/wss-jsrex.mjs
import { serve, upgrade, readFile, Response } from 'rt:std'
import { env } from 'rt:io'

const BODY = 'hello world\n'
const PORT = Number(env('BENCH_PORT') ?? 18444)
const CERT = env('BENCH_CERT') ?? ''
const KEY = env('BENCH_KEY') ?? ''

if (!CERT || !KEY) throw new Error('wss-jsrex.mjs: BENCH_CERT and BENCH_KEY are required')

const the_error = (error) => error
const noop = () => {}

const echo = async (socket) => {
  for await (const frame of socket.frames()) {
    const sent = await socket.send(frame.data).catch(the_error)
    if (sent instanceof Error) return
  }
}

const cert = await readFile(CERT, { encoding: 'utf8' })
const key = await readFile(KEY, { encoding: 'utf8' })
const server = serve({ host: '127.0.0.1', port: PORT, backlog: 1024, tls: { cert, key } }, (request) => {
  const socket = upgrade(request)
  if (!socket) return new Response(BODY, { headers: { 'content-type': 'text/plain' } })
  echo(socket).catch(noop)
  return socket.response
})

console.log('listening:' + server.port)
