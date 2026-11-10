import { readFileSync } from 'node:fs'
import { createServer } from 'node:https'

const PORT = Number(process.env.PORT ?? 18443)
const CERT = process.env.CERT ?? ''
const KEY = process.env.KEY ?? ''
const MODE = process.env.MODE ?? 'hello'
const FILE = process.env.FILE ?? ''
const BODY = 'x'.repeat(12)

const cert = readFileSync(CERT)
const key = readFileSync(KEY)
const cached = MODE === 'file' ? readFileSync(FILE) : null

const server = createServer({ cert, key }, (request, response) => {
  if (MODE === 'file') {
    response.writeHead(200, {
      'content-type': 'application/octet-stream',
      'content-length': cached.length,
    })
    response.end(cached)
    return
  }
  if (MODE === 'echo') {
    request.resume()
    request.on('end', () => {
      response.writeHead(200, { 'content-type': 'text/plain', 'content-length': 2 })
      response.end('ok')
    })
    return
  }
  response.writeHead(200, { 'content-type': 'text/plain', 'content-length': BODY.length })
  response.end(BODY)
})

server.listen(
  { port: PORT, host: '127.0.0.1', reusePort: process.env.REUSEPORT === '1' },
  () => console.log('listening:' + PORT),
)
