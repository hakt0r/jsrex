import { test, assert } from 'test:runner'
import { tcp, TcpSocket } from '../rt/net/tcp.js'

const calls = []
let replies = {}
let pending_connect = null

const last = (name) => calls.filter((call) => call[0] === name).at(-1)
const rejection = (promise) => promise.then(() => null, (error) => error)
const reset = () => {
  calls.length = 0
  replies = {}
  pending_connect = null
}

globalThis.core = {
  op(name, ...args) {
    calls.push([name, ...args])
    if (name === 'op_net_tcp_connect_new') return { id: 41 }
    if (name === 'op_net_tcp_connect_cancel') return undefined
    if (name === 'op_net_stream_set_nodelay') return undefined
    if (name === 'op_net_tcp_connect') {
      const handler = replies[name]
      if (typeof handler === 'function') return handler(...args)
      const deferred = Promise.withResolvers()
      pending_connect = deferred
      return deferred.promise
    }
    return Promise.resolve({ ok: true, n: 0 })
  },
  view(ref, owned) {
    return { ref, owned }
  },
  release() {},
}

await test('tcp.connect carries host, port and timeout and returns a TcpSocket', async () => {
  reset()
  const pending = tcp.connect({ host: '10.0.0.2', port: 6000, timeout: 250, noDelay: true })
  const call = last('op_net_tcp_connect')[1]
  assert.equal(call.id, 41)
  assert.equal(call.host, '10.0.0.2')
  assert.equal(call.port, 6000)
  assert.equal(call.timeoutMs, 250)
  pending_connect.resolve({ id: 51, fd: 19 })
  const socket = await pending
  assert.ok(socket instanceof TcpSocket)
  assert.equal(socket.id, 51)
  assert.equal(socket.fd, 19)
  assert.deepEqual(calls.filter((entry) => entry[0] === 'op_net_stream_set_nodelay').at(-1).slice(1), [51, true])
})

await test('tcp.connect accepts (host, port, options) and defaults the host', async () => {
  reset()
  const pending = tcp.connect('127.0.0.1', 6010, { timeout: 100 })
  const call = last('op_net_tcp_connect')[1]
  assert.equal(call.host, '127.0.0.1')
  assert.equal(call.port, 6010)
  assert.equal(call.timeoutMs, 100)
  pending_connect.resolve({ id: 52, fd: 20 })
  const socket = await pending
  assert.equal(socket.fd, 20)

  reset()
  const defaulted = tcp.connect({ port: 6011 })
  const fallback = last('op_net_tcp_connect')[1]
  assert.equal(fallback.host, '127.0.0.1')
  assert.equal(fallback.port, 6011)
  pending_connect.resolve({ id: 53, fd: 21 })
  assert.equal((await defaulted).fd, 21)
})

await test('tcp.connect maps TimedOut to TimeoutError', async () => {
  reset()
  replies.op_net_tcp_connect = () =>
    Promise.reject(Object.assign(new Error('late'), { name: 'TimedOut' }))
  const error = await rejection(tcp.connect({ host: '127.0.0.1', port: 6000, timeout: 25 }))
  assert.equal(error.name, 'TimeoutError')
  assert.equal(error.code, 'ETIMEDOUT')
})

await test('abort cancels an in-flight connect and rejects with AbortError', async () => {
  reset()
  const controller = new AbortController()
  const pending = tcp.connect({ host: '127.0.0.1', port: 6000, signal: controller.signal })
  assert.equal(pending_connect !== null, true)
  controller.abort()
  pending_connect.resolve({ id: 54, fd: 22 })
  const error = await rejection(pending)
  assert.equal(error.name, 'AbortError')
  assert.equal(last('op_net_tcp_connect_cancel')[1], 41)
  assert.equal(calls.some((call) => call[0] === 'op_net_stream_set_nodelay'), false)
})
