import { test, assert } from 'test:runner'
import { unix, UnixSocket } from '../rt/net/unix.js'

const calls = []
const released = []
const closed_fds = []
let next_id = 7
let replies = {}
let pending_recv = null

const push_reply = (name, value) => { replies = { ...replies, [name]: value } }
const reset = () => {
  calls.length = 0
  released.length = 0
  closed_fds.length = 0
  replies = {}
  pending_recv = null
}

globalThis.core = {
  op(name, ...args) {
    calls.push([name, ...args])
    if (name === 'op_net_unix_close_fd') {
      closed_fds.push(args[0])
      return undefined
    }
    if (name === 'op_net_unix_cancel') {
      if (pending_recv !== null) {
        const { resolve } = pending_recv
        pending_recv = null
        resolve({ data: { arena: 9, offset: 0, len: 5 }, fds: [42] })
      }
      return undefined
    }
    const handler = replies[name]
    if (typeof handler === 'function') return Promise.resolve(handler(...args))
    if (handler !== undefined) return Promise.resolve(handler)
    if (name === 'op_net_unix_recv') {
      const deferred = Promise.withResolvers()
      pending_recv = deferred
      return deferred.promise
    }
    return Promise.resolve(name === 'op_net_unix_connect' ? { id: next_id++ } : { n: 0, ok: true })
  },
  view(ref, owned) {
    return { ref, owned }
  },
  release(ref) {
    released.push(ref)
  },
}

const rejection = (promise) => promise.then(() => null, (error) => error)
const last = (name) => calls.filter((call) => call[0] === name).at(-1)

await test('connect passes path and abstract addresses', async () => {
  reset()
  const by_path = await unix.connect('/run/user/1000/bus')
  assert.equal(last('op_net_unix_connect')[1].path, '/run/user/1000/bus')
  assert.equal(last('op_net_unix_connect')[1].abstract, undefined)
  assert.equal(by_path.id, 7)
  assert.ok(by_path instanceof UnixSocket)

  const by_abstract = await unix.connect({ abstract: 'dbus-test' })
  assert.equal(last('op_net_unix_connect')[1].abstract, 'dbus-test')
  assert.equal(last('op_net_unix_connect')[1].path, undefined)
  assert.equal(by_abstract.id, 8)
})

await test('sendmsg forwards bytes, fds and timeout and returns the count', async () => {
  reset()
  const sock = await unix.connect('/tmp/bus')
  const sent = await sock.sendmsg('hi', [3, 4], { timeout: 250 })
  const call = last('op_net_unix_send')
  assert.equal(call[1].id, sock.id)
  assert.deepEqual([...call[1].data], [104, 105])
  assert.deepEqual(call[1].fds, [3, 4])
  assert.equal(call[1].timeoutMs, 250)
  assert.equal(sent, 0)
})

await test('recvmsg returns a zero-copy view and descriptors', async () => {
  reset()
  const sock = await unix.connect('/tmp/bus')
  push_reply('op_net_unix_recv', {
    data: { arena: 3, offset: 16, len: 4 },
    fds: [11, 12],
  })
  const message = await sock.recvmsg({ timeout: 50 })
  assert.deepEqual(message.data.ref, { arena: 3, offset: 16, len: 4 })
  assert.equal(message.data.owned, true)
  assert.deepEqual(message.fds, [11, 12])
  assert.equal(last('op_net_unix_recv')[1].timeoutMs, 50)

  push_reply('op_net_unix_recv', null)
  assert.equal(await sock.recvmsg(), null)
})

await test('timed out native ops reject with TimeoutError', async () => {
  reset()
  const sock = await unix.connect('/tmp/bus')
  push_reply('op_net_unix_recv', () => Promise.reject(Object.assign(new Error('late'), { name: 'TimedOut' })))
  const error = await rejection(sock.recvmsg({ timeout: 25 }))
  assert.equal(error.name, 'TimeoutError')
  assert.equal(error.code, 'ETIMEDOUT')
})

await test('abort cancels recv and discards any late payload and fds', async () => {
  reset()
  const sock = await unix.connect('/tmp/bus')
  const controller = new AbortController()
  const pending = sock.recvmsg({ signal: controller.signal })
  controller.abort()
  const error = await rejection(pending)
  assert.equal(error.name, 'AbortError')
  assert.ok(calls.some((call) => call[0] === 'op_net_unix_cancel' && call[1] === sock.id))
  assert.deepEqual(released, [{ arena: 9, offset: 0, len: 5 }])
  assert.deepEqual(closed_fds, [42])
})

await test('close and closeFd route through the runtime', async () => {
  reset()
  const sock = await unix.connect('/tmp/bus')
  assert.equal(await sock.sendmsg('x', [], { signal: new AbortController().signal }), 0)
  sock.closeFd(21)
  await sock.close()
  await sock.close()
  assert.deepEqual(closed_fds, [21])
  assert.equal(calls.filter((call) => call[0] === 'op_net_unix_close').length, 1)
  const error = await rejection(sock.sendmsg('x'))
  assert.ok(error instanceof Error)
})
