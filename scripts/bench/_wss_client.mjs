import { randomBytes } from 'node:crypto'
import tls from 'node:tls'

const port = Number(process.env.PORT ?? 18444)
const conns = Number(process.env.CONNS ?? 16)
const dur = Number(process.env.DUR_MS ?? 3000)
const size = Number(process.env.SIZE ?? 64)

const mask = randomBytes(4)
const payload = Buffer.alloc(size, 0x61)
for (let i = 0; i < size; i++) payload[i] ^= mask[i & 3]
const head = Buffer.alloc(size < 126 ? 2 : size < 65536 ? 4 : 10)
head[0] = 0x81
if (size < 126) head[1] = 0x80 | size
else if (size < 65536) {
  head[1] = 0x80 | 126
  head.writeUInt16BE(size, 2)
} else {
  head[1] = 0x80 | 127
  head.writeBigUInt64BE(BigInt(size), 2)
}
const frame = Buffer.concat([head, mask, payload])
const handshake =
  `GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n` +
  `Sec-WebSocket-Key: ${randomBytes(16).toString('base64')}\r\nSec-WebSocket-Version: 13\r\n\r\n`

let messages = 0
let bytes = 0
let errors = 0
const lat = []
const end = Date.now() + dur

const connect = () =>
  new Promise((resolve, reject) => {
    let buffer = Buffer.alloc(0)
    let upgraded = false
    let pending = null
    const socket = tls.connect(
      { host: '127.0.0.1', port, servername: 'localhost', rejectUnauthorized: false },
      () => socket.write(handshake),
    )
    const parse = () => {
      if (buffer.length < 2) return
      const short = buffer[1] & 0x7f
      let off = 2
      let len = short
      if (short === 126) {
        if (buffer.length < 4) return
        len = buffer.readUInt16BE(2)
        off = 4
      } else if (short === 127) {
        if (buffer.length < 10) return
        len = Number(buffer.readBigUInt64BE(2))
        off = 10
      }
      if (buffer.length < off + len) return
      buffer = buffer.subarray(off + len)
      if (pending) {
        const resolveFrame = pending
        pending = null
        resolveFrame()
      }
    }
    const onData = (chunk) => {
      buffer = Buffer.concat([buffer, chunk])
      if (!upgraded) {
        const at = buffer.indexOf('\r\n\r\n')
        if (at < 0) return
        const head = buffer.subarray(0, at).toString()
        if (!head.includes(' 101 ')) {
          errors += 1
          reject(new Error(head.split('\r\n')[0]))
          socket.destroy()
          return
        }
        buffer = buffer.subarray(at + 4)
        upgraded = true
        resolve({
          socket,
          wait: () =>
            new Promise((resolveFrame) => {
              pending = resolveFrame
              socket.write(frame)
            }),
        })
      }
      parse()
    }
    socket.on('data', onData)
    socket.on('error', () => {
      errors += 1
      reject(new Error('socket error'))
    })
  })

const loop = async (conn) => {
  while (Date.now() < end) {
    const started = process.hrtime.bigint()
    await conn.wait()
    lat.push(Number(process.hrtime.bigint() - started) / 1000)
    messages += 1
    bytes += size
  }
}

const started = Date.now()
await Promise.all(
  Array.from({ length: conns }, () =>
    connect()
      .then(loop)
      .catch(() => null),
  ),
)
const seconds = (Date.now() - started) / 1000
lat.sort((a, b) => a - b)
const pct = (p) => lat[Math.min(lat.length - 1, Math.floor(lat.length * p))] ?? 0
console.log(
  JSON.stringify({
    messages,
    bytes,
    errors,
    rps: messages / seconds,
    mbps: bytes / seconds / 1e6,
    p50: pct(0.5),
    p99: pct(0.99),
  }),
)
