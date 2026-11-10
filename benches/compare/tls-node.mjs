// Node HTTPS (HTTP/1.1 only) hello-world server.
//
//   BENCH_PORT=18443 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     node benches/compare/tls-node.mjs
import { readFileSync } from 'node:fs'
import { createServer } from 'node:https'

const BODY = 'hello world\n'
const PORT = Number(process.env.BENCH_PORT ?? 18443)
const CERT = process.env.BENCH_CERT ?? ''
const KEY = process.env.BENCH_KEY ?? ''

if (!CERT || !KEY) throw new Error('tls-node.mjs: BENCH_CERT and BENCH_KEY are required')

const server = createServer({ cert: readFileSync(CERT), key: readFileSync(KEY) }, (request, response) => {
  response.writeHead(200, { 'content-type': 'text/plain', 'content-length': Buffer.byteLength(BODY) })
  response.end(BODY)
})
server.listen(PORT, '127.0.0.1', () => console.log('listening:' + PORT))
