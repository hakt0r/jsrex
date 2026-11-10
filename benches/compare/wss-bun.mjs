// Bun WebSocket-over-TLS echo server for the protocol benchmark.
//
//   BENCH_PORT=18444 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     bun benches/compare/wss-bun.mjs
import { readFileSync } from 'node:fs'

const PORT = Number(process.env.BENCH_PORT ?? 18444)
const CERT = process.env.BENCH_CERT ?? ''
const KEY = process.env.BENCH_KEY ?? ''

if (!CERT || !KEY) throw new Error('wss-bun.mjs: BENCH_CERT and BENCH_KEY are required')

Bun.serve({
  port: PORT,
  hostname: '127.0.0.1',
  tls: { cert: readFileSync(CERT), key: readFileSync(KEY) },
  fetch(request, server) {
    if (server.upgrade(request)) return
    return new Response('hello world\n', { headers: { 'content-type': 'text/plain' } })
  },
  websocket: {
    message(socket, message) {
      socket.send(message)
    },
  },
})

console.log('listening:' + PORT)
