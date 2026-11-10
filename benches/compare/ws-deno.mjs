// Deno WebSocket echo server (cleartext) for the protocol benchmark.
//
//   BENCH_PORT=18082 deno run --allow-net --allow-env benches/compare/ws-deno.mjs
const PORT = Number(Deno.env.get('BENCH_PORT') ?? 18082)

Deno.serve({ port: PORT, hostname: '127.0.0.1' }, (request) => {
  if (request.headers.get('upgrade') !== 'websocket') {
    return new Response('hello world\n', { headers: { 'content-type': 'text/plain' } })
  }
  const { socket, response } = Deno.upgradeWebSocket(request)
  socket.onmessage = (event) => socket.send(event.data)
  return response
})

console.log('listening:' + PORT)
