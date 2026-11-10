// Node prior-knowledge HTTP/2 (cleartext) hello-world server.
//
//   BENCH_PORT=18081 node benches/compare/h2c-node.mjs
import { createServer } from 'node:http2'

const BODY = 'hello world\n'
const PORT = Number(process.env.BENCH_PORT ?? 18081)

const server = createServer()
server.on('stream', (stream) => {
  stream.respond({ ':status': 200, 'content-type': 'text/plain' })
  stream.end(BODY)
})
server.listen(PORT, '127.0.0.1', () => console.log('listening:' + PORT))
