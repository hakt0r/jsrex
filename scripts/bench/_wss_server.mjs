import { serve, upgrade, readFile, Response } from 'rt:std'
import { env } from 'rt:io'

const PORT = Number(env('PORT') ?? 18444)
const CERT = env('CERT') ?? ''
const KEY = env('KEY') ?? ''
const REUSE = env('REUSEPORT') === '1'

const failed = (error) => error
const noop = () => {}

const echo = async (socket) => {
  for await (const frame of socket.frames()) {
    const sent = await socket.send(frame.data).catch(failed)
    if (sent instanceof Error) return
  }
}

const cert = await readFile(CERT, { encoding: 'utf8' })
const key = await readFile(KEY, { encoding: 'utf8' })
const server = serve({ host: '127.0.0.1', port: PORT, backlog: 4096, reusePort: REUSE, tls: { cert, key } }, (request) => {
  const socket = upgrade(request)
  if (!socket) return new Response('hello', { headers: { 'content-type': 'text/plain' } })
  echo(socket).catch(noop)
  return socket.response
})

console.log('listening:' + server.port)
