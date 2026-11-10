// Node hello-world HTTP/1.1 server for the fair cross-runtime benchmark.
//
//   BENCH_PORT=18080 node benches/compare/node.mjs
const BODY = 'hello world\n'
const PORT = Number(process.env.BENCH_PORT ?? process.env.PORT ?? 18080)

const server = (await import('node:http')).createServer((request, response) => {
  response.writeHead(200, { 'content-type': 'text/plain', 'content-length': Buffer.byteLength(BODY) })
  response.end(BODY)
})

server.listen(PORT, '127.0.0.1', () => console.log('listening:' + PORT))
