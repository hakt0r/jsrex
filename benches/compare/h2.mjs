// jsrex HTTPS server negotiating h2 through ALPN, for the protocol benchmark.
//
//   BENCH_PORT=18443 BENCH_CERT=/tmp/cert.pem BENCH_KEY=/tmp/key.pem \
//     jsrex run benches/compare/h2.mjs
//
// The same listener advertises h2 then http/1.1; the benchmark client offers
// both, so a negotiated h1 connection is visible as a different protocol rather
// than silently counted as h2.
import { serve, readFile, Response } from 'rt:std'
import { env } from 'rt:io'

const BODY = 'hello world\n'
const PORT = Number(env('BENCH_PORT') ?? 18443)
const CERT = env('BENCH_CERT') ?? ''
const KEY = env('BENCH_KEY') ?? ''

if (!CERT || !KEY) throw new Error('h2.mjs: BENCH_CERT and BENCH_KEY must point at a PEM cert and key')

const cert = await readFile(CERT, { encoding: 'utf8' })
const key = await readFile(KEY, { encoding: 'utf8' })
const server = serve(
  { host: '127.0.0.1', port: PORT, backlog: 1024, tls: { cert, key } },
  () => new Response(BODY, { headers: { 'content-type': 'text/plain' } }),
)

console.log('listening:' + server.port)
