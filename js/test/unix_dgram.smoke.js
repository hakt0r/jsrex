import { test, assert } from 'test:runner'
import { unix } from '../rt/net/unix.js'

const calls = []
const released = []
let replies = {}
let pending = null

const last = (name) => calls.filter((call) => call[0] === name).at(-1)
const rejection = (promise) => promise.then(() => null, (error) => error)
const reset = () => {
  calls.length = 0
  released.length = 0
  replies = {}
  pending = null
}

globalThis.core = {
  op(name, ...args) {
    calls.push([name, ...args])
    if (name === 'op_net_unix_dgram_cancel') {
      if (pending !== null) {
        const { resolve } = pending
        pending = null
        resolve({ data: { arena: 4, offset: 0, len: 2 }, from: null, cred: null })
      }
      return undefined
    }
    const handler = replies[name]
    if (typeof handler === 'function') return Promise.resolve(handler(...args))
    if (handler !== undefined) return Promise.resolve(handler)
    if (name === 'op_net_unix_dgram_bind') {
      return { id: 21, fd: 12, path: args[0].path ?? null, abstract: args[0].abstract ?? null }
    }
    if (name === 'op_net_unix_dgram_recv') {
      const deferred = Promise.withResolvers()
      pending = deferred
      return deferred.promise
    }
    return Promise.resolve({ ok: true, n: 0 })
  },
  view(ref, owned) {
    return { ref, owned }
  },
  release(ref) {
    released.push(ref)
  },
}

await test('dgram bind carries path/abstract/passCred and exposes its fd', async () => {
  reset()
  const dgram = await unix.dgram.bind('/tmp/d.sock', { mode: 0o600, passCred: true })
  assert.equal(dgram.id, 21)
  assert.equal(dgram.fd, 12)
  assert.equal(dgram.path, '/tmp/d.sock')
  const args = last('op_net_unix_dgram_bind')[1]
  assert.equal(args.path, '/tmp/d.sock')
  assert.equal(args.mode, 0o600)
  assert.equal(args.passCred, true)

  await unix.dgram.bind({ abstract: 'bus' })
  assert.equal(last('op_net_unix_dgram_bind')[1].abstract, 'bus')
})

await test('dgram send encodes bytes and recv decodes source and credentials', async () => {
  reset()
  const dgram = await unix.dgram.bind({ path: '/tmp/d.sock' })
  await dgram.send('hi', { abstract: 'peer' }, { timeout: 250 })
  const call = last('op_net_unix_dgram_send')[1]
  assert.equal(call.id, dgram.id)
  assert.deepEqual([...call.data], [104, 105])
  assert.equal(call.abstract, 'peer')
  assert.equal(call.timeoutMs, 250)

  replies.op_net_unix_dgram_recv = {
    data: { arena: 4, offset: 2, len: 3 },
    from: { path: null, abstract: 'peer' },
    cred: { pid: 3, uid: 1000, gid: 100 },
  }
  const message = await dgram.recv({ timeout: 50 })
  assert.deepEqual(message.data.ref, { arena: 4, offset: 2, len: 3 })
  assert.equal(message.data.owned, true)
  assert.deepEqual(message.from, { abstract: 'peer' })
  assert.deepEqual(message.cred, { pid: 3, uid: 1000, gid: 100 })
  assert.deepEqual(last('op_net_unix_dgram_recv')[1], { id: dgram.id, timeoutMs: 50 })
})

await test('dgram timeout-0, abort cancel and close route through ops', async () => {
  reset()
  const dgram = await unix.dgram.bind({ path: '/tmp/d.sock' })
  replies.op_net_unix_dgram_recv = null
  assert.equal(await dgram.recv({ timeout: 0 }), null)
  assert.deepEqual(last('op_net_unix_dgram_recv')[1], { id: dgram.id, timeoutMs: 0 })
  replies = {}

  const controller = new AbortController()
  const waiting = dgram.recv({ signal: controller.signal })
  controller.abort()
  assert.equal((await rejection(waiting)).name, 'AbortError')
  assert.deepEqual(released, [{ arena: 4, offset: 0, len: 2 }])

  await dgram.close()
  await dgram.close()
  assert.equal(calls.filter((call) => call[0] === 'op_net_unix_dgram_close').length, 1)
})
