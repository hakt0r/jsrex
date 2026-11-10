// Node WebSocket-over-TLS echo server on the built-in HTTPS upgrade seam.
//
//   BENCH_PORT=18444 BENCH_CERT=cert.pem BENCH_KEY=key.pem \
//     node benches/compare/wss-node.mjs
import { readFileSync } from 'node:fs'
import { createServer } from 'node:https'
import { createHash } from 'node:crypto'

const PORT = Number(process.env.BENCH_PORT ?? 18444)
const CERT = process.env.BENCH_CERT ?? ''
const KEY = process.env.BENCH_KEY ?? ''
const GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'

if (!CERT || !KEY) throw new Error('wss-node.mjs: BENCH_CERT and BENCH_KEY are required')

const frame = (opcode, payload) => {
  const length = payload.length
  const header = length < 126 ? Buffer.alloc(2) : length < 65536 ? Buffer.alloc(4) : Buffer.alloc(10)
  header[0] = 0x80 | opcode
  if (length < 126) header[1] = length
  else if (length < 65536) {
    header[1] = 126
    header.writeUInt16BE(length, 2)
  } else {
    header[1] = 127
    header.writeBigUInt64BE(BigInt(length), 2)
  }
  return Buffer.concat([header, payload])
}

const upgrade = (request, socket) => {
  const accept = createHash('sha1').update(request.headers['sec-websocket-key'] + GUID).digest('base64')
  socket.write(
    'HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n' +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
  )
  socket.setNoDelay(true)
  let buffered = Buffer.alloc(0)
  socket.on('data', (chunk) => {
    buffered = Buffer.concat([buffered, chunk])
    buffered = drain(buffered, socket)
  })
  socket.on('error', () => socket.destroy())
}

const drain = (buffer, socket) => {
  while (buffer.length >= 2) {
    const opcode = buffer[0] & 0x0f
    const masked = (buffer[1] & 0x80) !== 0
    let length = buffer[1] & 0x7f
    let offset = 2
    if (length === 126) {
      if (buffer.length < 4) return buffer
      length = buffer.readUInt16BE(2)
      offset = 4
    } else if (length === 127) {
      if (buffer.length < 10) return buffer
      length = Number(buffer.readBigUInt64BE(2))
      offset = 10
    }
    const maskBytes = masked ? 4 : 0
    if (buffer.length < offset + maskBytes + length) return buffer
    const mask = masked ? buffer.subarray(offset, offset + 4) : null
    offset += maskBytes
    const payload = Buffer.from(buffer.subarray(offset, offset + length))
    if (mask) for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i & 3]
    buffer = buffer.subarray(offset + length)
    if (opcode === 8) {
      socket.end(frame(8, payload))
      return Buffer.alloc(0)
    }
    if (opcode === 9) socket.write(frame(10, payload))
    else if (opcode === 1 || opcode === 2) socket.write(frame(opcode, payload))
  }
  return buffer
}

const server = createServer(
  { cert: readFileSync(CERT), key: readFileSync(KEY) },
  (request, response) => {
    response.writeHead(200, { 'content-type': 'text/plain' })
    response.end('hello world\n')
  },
)
server.on('upgrade', upgrade)
server.listen(PORT, '127.0.0.1', () => console.log('listening:' + PORT))
