import { test, assert } from 'test:runner'
import { unix, UnixListener, UnixSocket } from '../rt/net/unix.js'
import { tcp, TcpListener, TcpSocket } from '../rt/net/tcp.js'

const calls = []
let replies = {}
let pending_accept = null

const last = (name) => calls.filter((call) => call[0] === name).at(-1)
const rejection = (promise) => promise.then(() => null, (error) => error)
const reset = () => {
  calls.length = 0
  replies = {}
  pending_accept = null
}

globalThis.core = {
  op(name, ...args) {
    calls.push([name, ...args])
    if (name === 'op_net_stream_accept_cancel') {
      if (pending_accept !== null) {
        const { resolve } = pending_accept
        pending_accept = null
        resolve({ id: 77, fd: 17 })
      }
      return undefined
    }
    const handler = replies[name]
    if (typeof handler === 'function') return Promise.resolve(handler(...args))
    if (handler !== undefined) return Promise.resolve(handler)
    if (name === 'op_net_stream_listen') {
      return { id: 31, fd: 13, path: args[0].path ?? null, abstract: args[0].abstract ?? null, host: args[0].host ?? null, port: args[0].port ?? 0 }
    }
    if (name === 'op_net_stream_accept') {
      const deferred = Promise.withResolvers()
      pending_accept = deferred
      return deferred.promise
    }
    if (name === 'op_net_stream_peer_cred') return { pid: 9, uid: 1000, gid: 100 }
    if (name === 'op_net_stream_peer_addr') return { host: '127.0.0.1', port: 6000 }
    if (name === 'op_net_stream_set_nodelay') return undefined
    return Promise.resolve({ ok: true, n: 0 })
  },
  view(ref, owned) {
    return { ref, owned }
  },
  release() {},
}

await test('unix.listen binds path/abstract and adopts an inherited fd', async () => {
  reset()
  const listener = await unix.listen('/tmp/x.sock', { backlog: 12, mode: 0o600 })
  assert.ok(listener instanceof UnixListener)
  assert.equal(listener.id, 31)
  assert.equal(listener.fd, 13)
  assert.equal(listener.path, '/tmp/x.sock')
  const args = last('op_net_stream_listen')[1]
  assert.equal(args.transport, 'unix')
  assert.equal(args.path, '/tmp/x.sock')
  assert.equal(args.backlog, 12)
  assert.equal(args.mode, 0o600)

  const adopted = await unix.listen({ fd: 9 })
  assert.equal(last('op_net_stream_listen')[1].fd, 9)
  assert.equal(adopted.id, 31)
})

await test('listener.accept returns a UnixSocket and forwards timeout/cancel', async () => {
  reset()
  const listener = await unix.listen({ path: '/tmp/x.sock' })
  const pending = listener.accept({ timeout: 250 })
  const args = last('op_net_stream_accept')[1]
  assert.equal(args.id, listener.id)
  assert.equal(args.timeoutMs, 250)
  pending_accept.resolve({ id: 41, fd: 14 })
  pending_accept = null
  const socket = await pending
  assert.ok(socket instanceof UnixSocket)
  assert.equal(socket.fd, 14)

  replies.op_net_stream_accept = null
  assert.equal(await listener.accept({ timeout: 0 }), null)
  assert.equal(last('op_net_stream_accept')[1].timeoutMs, 0)
  replies = {}

  const controller = new AbortController()
  const aborted = listener.accept({ signal: controller.signal })
  controller.abort()
  assert.equal((await rejection(aborted)).name, 'AbortError')
  assert.equal(last('op_net_stream_accept_cancel')[1], listener.id)
  assert.ok(calls.some((call) => call[0] === 'op_net_unix_close' && call[1].id === 77))
  await listener.close()
  await listener.close()
  assert.equal(calls.filter((call) => call[0] === 'op_net_stream_close').length, 1)
})

await test('stream peer cred, peer address, no-delay and timeout-0 recvmsg route through ops', async () => {
  reset()
  const socket = new UnixSocket()
  socket._attach({ id: 55, fd: 15 })
  assert.deepEqual(await socket.peerCred(), { pid: 9, uid: 1000, gid: 100 })
  assert.deepEqual(last('op_net_stream_peer_cred')[1], { id: 55 })
  assert.deepEqual(await socket.peerAddress(), { host: '127.0.0.1', port: 6000 })
  assert.deepEqual(last('op_net_stream_peer_addr')[1], { id: 55 })
  socket.setNoDelay(true)
  assert.deepEqual(last('op_net_stream_set_nodelay').slice(1), [55, true])
  replies.op_net_unix_recv = null
  assert.equal(await socket.recvmsg({ timeout: 0 }), null)
  assert.deepEqual(last('op_net_unix_recv')[1], { id: 55, timeoutMs: 0 })
})

await test('tcp.listen uses the tcp transport, validates the port and accept yields a TcpSocket', async () => {
  reset()
  const listener = await tcp.listen({ host: '127.0.0.1', port: 0 })
  assert.ok(listener instanceof TcpListener)
  const args = last('op_net_stream_listen')[1]
  assert.equal(args.transport, 'tcp')
  assert.equal(args.host, '127.0.0.1')
  const bad_port = await rejection(tcp.listen({ host: '127.0.0.1', port: 70000 }))
  assert.ok(bad_port instanceof Error)
  const pending = listener.accept()
  pending_accept.resolve({ id: 61, fd: 16 })
  const socket = await pending
  assert.ok(socket instanceof TcpSocket)
  assert.equal(socket.fd, 16)
})
