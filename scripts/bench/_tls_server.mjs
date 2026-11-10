import { serve, readFile, Response } from 'rt:std'
import { env } from 'rt:io'
import { file } from 'rt:net'

const PORT = Number(env('PORT') ?? 18443)
const CERT = env('CERT') ?? ''
const KEY = env('KEY') ?? ''
const MODE = env('MODE') ?? 'hello'
const FILE = env('FILE') ?? ''
const SIZE = Number(env('SIZE') ?? 12)
const BODY = 'x'.repeat(SIZE)

const cert = await readFile(CERT, { encoding: 'utf8' })
const key = await readFile(KEY, { encoding: 'utf8' })

const handler = async (request) => {
  if (MODE === 'file') return new Response(file(FILE), { headers: { 'content-type': 'application/octet-stream' } })
  if (MODE === 'sink') {
    return new Response('ok', { headers: { 'content-type': 'text/plain' } })
  }
  if (MODE === 'stream') {
    return new Response(
      new ReadableStream({
        start(controller) {
          controller.enqueue(new TextEncoder().encode(BODY))
          controller.close()
        },
      }),
      { headers: { 'content-type': 'text/plain' } },
    )
  }
  if (MODE === 'bare') return new Response(BODY)
  if (MODE === 'echo') {
    const bytes = await request.bytes().catch(() => new Uint8Array(0))
    return new Response('ok', {
      headers: {
        'content-type': 'text/plain',
        'x-len': String(bytes.length),
        'x-tail': String(bytes[bytes.length - 1] ?? 0),
      },
    })
  }
  return new Response(BODY, { headers: { 'content-type': 'text/plain' } })
}

const reusePort = env('REUSEPORT') === '1'
const PLAIN = env('PLAIN') ?? ''
const config = { host: '127.0.0.1', port: PORT, backlog: 4096, reusePort }
// PLAIN=net → rt:net's compact (raw head) server; PLAIN=h2c → rt-http's cleartext
// path (the same staged-request machinery the TLS server uses).
if (PLAIN === 'h2c') config.h2c = true
else if (PLAIN !== 'net') Object.assign(config, { tls: { cert, key } })
const server = serve(config, handler)
console.log('listening:' + server.port)
