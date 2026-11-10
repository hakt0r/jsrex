const PORT = Number(process.env.PORT ?? 18444)
const CERT = process.env.CERT ?? ''
const KEY = process.env.KEY ?? ''

const cert = await Bun.file(CERT).text()
const key = await Bun.file(KEY).text()

const server = Bun.serve({
  hostname: '127.0.0.1',
  port: PORT,
  reusePort: process.env.REUSEPORT === '1',
  tls: { cert, key },
  fetch(request, server) {
    if (server.upgrade(request)) return
    return new Response('hello')
  },
  websocket: {
    message(socket, message) {
      socket.send(message)
    },
  },
})

console.log('listening:' + server.port)
