// Deno WebSocket-over-TLS echo server for the protocol benchmark.
//
//   BENCH_PORT=18444 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     deno run --allow-net --allow-env --allow-read benches/compare/wss-deno.mjs
const PORT = Number(Deno.env.get('BENCH_PORT') ?? 18444)
const CERT = Deno.env.get('BENCH_CERT') ?? ''
const KEY = Deno.env.get('BENCH_KEY') ?? ''

if (!CERT || !KEY) throw new Error('wss-deno.mjs: BENCH_CERT and BENCH_KEY are required')

Deno.serve(
  {
    port: PORT,
    hostname: '127.0.0.1',
    cert: await Deno.readTextFile(CERT),
    key: await Deno.readTextFile(KEY),
  },
  (request) => {
    if (request.headers.get('upgrade') !== 'websocket') {
      return new Response('hello world\n', { headers: { 'content-type': 'text/plain' } })
    }
    const { socket, response } = Deno.upgradeWebSocket(request)
    socket.onmessage = (event) => socket.send(event.data)
    return response
  },
)

console.log('listening:' + PORT)
