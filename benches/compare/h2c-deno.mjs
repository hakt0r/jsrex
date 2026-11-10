// Deno prior-knowledge HTTP/2 (cleartext) hello-world server.
//
//   BENCH_PORT=18081 deno run --allow-net --allow-env benches/compare/h2c-deno.mjs
const BODY = 'hello world\n'
const PORT = Number(Deno.env.get('BENCH_PORT') ?? 18081)

Deno.serve(
  { port: PORT, hostname: '127.0.0.1' },
  () => new Response(BODY, { headers: { 'content-type': 'text/plain' } }),
)

console.log('listening:' + PORT)
