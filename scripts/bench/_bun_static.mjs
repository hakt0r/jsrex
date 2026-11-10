const PORT = Number(process.env.PORT ?? 18443)
const CERT = process.env.CERT ?? ''
const KEY = process.env.KEY ?? ''

const cert = await Bun.file(CERT).text()
const key = await Bun.file(KEY).text()
const body = 'hello'

const server = Bun.serve({
  hostname: '127.0.0.1',
  port: PORT,
  reusePort: process.env.REUSEPORT === '1',
  tls: { cert, key },
  static: {
    '/': new Response(body, { headers: { 'content-type': 'text/plain' } }),
  },
  async fetch() {
    return new Response('fallback')
  },
})

console.log('listening:' + server.port)
