// jsrex hello-world HTTP/1.1 server for the fair cross-runtime benchmark.
//
//   BENCH_PORT=18080 jsrex run benches/compare/jsrex.mjs
import { serve, Response } from 'rt:std'
import { env } from 'rt:io'

const BODY = 'hello world\n'
const PORT = Number(env('BENCH_PORT') ?? 18080)

const server = serve(
  { host: '127.0.0.1', port: PORT, backlog: 1024 },
  () => new Response(BODY, { headers: { 'content-type': 'text/plain' } }),
)

console.log('listening:' + server.port)
