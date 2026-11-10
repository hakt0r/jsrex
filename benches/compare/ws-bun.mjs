// Bun WebSocket echo server (cleartext) for the protocol benchmark.
//
//   BENCH_PORT=18082 bun benches/compare/ws-bun.mjs
const PORT = Number(process.env.BENCH_PORT ?? 18082)

Bun.serve({
  port: PORT,
  hostname: '127.0.0.1',
  fetch(request, server) {
    if (server.upgrade(request)) return
    return new Response('hello world\n', { headers: { 'content-type': 'text/plain' } })
  },
  websocket: {
    message(socket, message) {
      socket.send(message)
    },
  },
})

console.log('listening:' + PORT)
