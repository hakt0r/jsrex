// Deno HTTPS + ALPN h2 hello-world server.
//
//   BENCH_PORT=18443 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     deno run --allow-net --allow-env --allow-read benches/compare/h2-deno.mjs
const BODY = 'hello world\n'
const PORT = Number(Deno.env.get('BENCH_PORT') ?? 18443)
const CERT = Deno.env.get('BENCH_CERT') ?? ''
const KEY = Deno.env.get('BENCH_KEY') ?? ''

if (!CERT || !KEY) throw new Error('h2-deno.mjs: BENCH_CERT and BENCH_KEY are required')

Deno.serve(
  {
    port: PORT,
    hostname: '127.0.0.1',
    cert: await Deno.readTextFile(CERT),
    key: await Deno.readTextFile(KEY),
  },
  () => new Response(BODY, { headers: { 'content-type': 'text/plain' } }),
)

console.log('listening:' + PORT)
