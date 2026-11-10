// Bun hello-world HTTP/1.1 server for the fair cross-runtime benchmark.
//
//   BENCH_PORT=18080 bun benches/compare/bun.mjs
const BODY = 'hello world\n'
const PORT = Number(process.env.BENCH_PORT ?? process.env.PORT ?? 18080)

Bun.serve({
  port: PORT,
  hostname: '127.0.0.1',
  idleTimeout: 120,
  fetch() {
    return new Response(BODY, { headers: { 'content-type': 'text/plain' } })
  },
})

console.log('listening:' + PORT)
