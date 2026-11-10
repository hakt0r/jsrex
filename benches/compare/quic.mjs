// jsrex HTTP/3-over-QUIC hello-world server, for the protocol benchmark.
//
//   BENCH_PORT=18443 BENCH_CERT=/tmp/cert.pem BENCH_KEY=/tmp/key.pem \
//     jsrex run benches/compare/quic.mjs
//
// The listener is UDP; the harness waits on the `listening:` line, not on a TCP
// probe.
import { serve } from 'rt:quic'
import { readFile } from 'rt:std'
import { env } from 'rt:io'

const BODY = 'hello world\n'
const PORT = Number(env('BENCH_PORT') ?? 18443)
const CERT = env('BENCH_CERT') ?? ''
const KEY = env('BENCH_KEY') ?? ''

if (!CERT || !KEY) throw new Error('quic.mjs: BENCH_CERT and BENCH_KEY must point at a PEM cert and key')

const cert = await readFile(CERT, { encoding: 'utf8' })
const key = await readFile(KEY, { encoding: 'utf8' })
const server = serve({ host: '127.0.0.1', port: PORT, cert, key }, () => ({
  status: 200,
  headers: { 'content-type': 'text/plain' },
  body: BODY,
}))

console.log('listening:' + server.port)
