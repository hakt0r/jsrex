// Bun HTTPS (HTTP/1.1) hello-world server.
//
//   BENCH_PORT=18443 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     bun benches/compare/tls-bun.mjs
import { readFileSync } from 'node:fs'

const BODY = 'hello world\n'
const PORT = Number(process.env.BENCH_PORT ?? 18443)
const CERT = process.env.BENCH_CERT ?? ''
const KEY = process.env.BENCH_KEY ?? ''

if (!CERT || !KEY) throw new Error('tls-bun.mjs: BENCH_CERT and BENCH_KEY are required')

Bun.serve({
  port: PORT,
  hostname: '127.0.0.1',
  tls: { cert: readFileSync(CERT), key: readFileSync(KEY) },
  fetch() {
    return new Response(BODY, { headers: { 'content-type': 'text/plain' } })
  },
})

console.log('listening:' + PORT)
