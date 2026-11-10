// jsrex prior-knowledge h2c (+ HTTP/1.1 fallback) hello-world server.
//
//   BENCH_PORT=18081 jsrex run benches/compare/h2c.mjs
//
// Same body and handler shape as the HTTP/1.1 comparison servers.
import { serve, Response } from 'rt:std'
import { env } from 'rt:io'

const BODY = 'hello world\n'
const PORT = Number(env('BENCH_PORT') ?? 18081)

const server = serve(
  { host: '127.0.0.1', port: PORT, backlog: 1024, h2c: true },
  () => new Response(BODY, { headers: { 'content-type': 'text/plain' } }),
)

console.log('listening:' + server.port)
