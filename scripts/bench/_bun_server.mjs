const PORT = Number(process.env.PORT ?? 18443)
const CERT = process.env.CERT ?? ''
const KEY = process.env.KEY ?? ''
const MODE = process.env.MODE ?? 'hello'
const FILE = process.env.FILE ?? ''
const BODY = 'x'.repeat(12)

const cert = await Bun.file(CERT).text()
const key = await Bun.file(KEY).text()

const server = Bun.serve({
  hostname: '127.0.0.1',
  port: PORT,
  reusePort: process.env.REUSEPORT === '1',
  tls: { cert, key },
  async fetch(request) {
    if (MODE === 'file') {
      return new Response(Bun.file(FILE), { headers: { 'content-type': 'application/octet-stream' } })
    }
    if (MODE === 'echo') {
      await request.arrayBuffer()
      return new Response('ok')
    }
    return new Response(BODY, { headers: { 'content-type': 'text/plain' } })
  },
})

console.log('listening:' + server.port)
