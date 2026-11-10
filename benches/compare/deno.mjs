// Deno hello-world HTTP/1.1 server for the fair cross-runtime benchmark.
//
//   BENCH_PORT=18080 deno run --allow-net --allow-env benches/compare/deno.mjs
const BODY = 'hello world\n'
const PORT = Number(Deno.env.get('BENCH_PORT') ?? 18080)

Deno.serve(
  { port: PORT, hostname: '127.0.0.1' },
  () => new Response(BODY, { headers: { 'content-type': 'text/plain' } }),
)

console.log('listening:' + PORT)
