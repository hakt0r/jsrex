// jsrex HTTPS hello-world server. The benchmark client offers only HTTP/1.1.
//
//   BENCH_PORT=18443 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     jsrex run benches/compare/tls-jsrex.mjs
import { serve, readFile, Response } from 'rt:std'
import { env } from 'rt:io'

const BODY = 'hello world\n'
const PORT = Number(env('BENCH_PORT') ?? 18443)
const CERT = env('BENCH_CERT') ?? ''
const KEY = env('BENCH_KEY') ?? ''

if (!CERT || !KEY) throw new Error('tls-jsrex.mjs: BENCH_CERT and BENCH_KEY are required')

const cert = await readFile(CERT, { encoding: 'utf8' })
const key = await readFile(KEY, { encoding: 'utf8' })
const server = serve(
  { host: '127.0.0.1', port: PORT, backlog: 1024, tls: { cert, key } },
  () => new Response(BODY, { headers: { 'content-type': 'text/plain' } }),
)

console.log('listening:' + server.port)
