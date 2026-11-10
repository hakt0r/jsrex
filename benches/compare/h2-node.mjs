// Node HTTPS + ALPN h2 hello-world server.
//
//   BENCH_PORT=18443 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     node benches/compare/h2-node.mjs
import { readFileSync } from 'node:fs'
import { createSecureServer } from 'node:http2'

const BODY = 'hello world\n'
const PORT = Number(process.env.BENCH_PORT ?? 18443)
const CERT = process.env.BENCH_CERT ?? ''
const KEY = process.env.BENCH_KEY ?? ''

if (!CERT || !KEY) throw new Error('h2-node.mjs: BENCH_CERT and BENCH_KEY are required')

const server = createSecureServer({
  cert: readFileSync(CERT),
  key: readFileSync(KEY),
  allowHTTP1: false,
})
server.on('stream', (stream) => {
  stream.respond({ ':status': 200, 'content-type': 'text/plain' })
  stream.end(BODY)
})
server.listen(PORT, '127.0.0.1', () => console.log('listening:' + PORT))
