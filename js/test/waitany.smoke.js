import { test, assert } from 'test:runner'
import { FD, waitAny } from '../rt/os/wait.js'

const calls = []
const watchers = new Map()
const submitted = []
let nextOp = 100
let nextCell = 200

globalThis.core = {
  op(name, ...args) {
    calls.push([name, ...args])
    if (name === 'op_sig_watch') {
      if (args[1] == null) watchers.delete(args[0])
      else watchers.set(args[0], args[1])
      return undefined
    }
    const pair = [nextOp++, nextCell++]
    submitted.push({ name, args, op: pair[0], cell: pair[1] })
    return pair
  },
}

const reset = () => {
  calls.length = 0
  watchers.clear()
  submitted.length = 0
}
const all = (name) => submitted.filter((entry) => entry.name === name)
const emit = (cell, value) => { watchers.get(cell).value = value }
const rejection = (promise) => promise.then(() => null, (error) => error)
const cancelled = (op) => calls.some((call) => call[0] === 'op_ring_cancel' && call[1] === op)

await test('waitAny returns the ready subset in input order and cancels the rest', async () => {
  reset()
  const promise = waitAny([7, { fd: 8, events: FD.WRITABLE }], { timeout: 1000 })
  const waits = all('op_ring_wait_fd')
  assert.deepEqual(waits.map((w) => w.args), [[7, FD.READABLE, false], [8, FD.WRITABLE, false]])
  const timer = all('op_ring_timeout').at(-1)
  emit(waits[1].cell, FD.WRITABLE)
  const ready = await promise
  assert.deepEqual(ready, [{ fd: 8, events: FD.WRITABLE }])
  assert.ok(cancelled(waits[0].op), 'idle wait cancelled')
  assert.ok(cancelled(timer.op), 'timer cancelled')
  assert.equal(watchers.size, 0, 'all cells unwatched')
})

await test('waitAny collects every fd that became ready in the same batch', async () => {
  reset()
  const promise = waitAny([5, 6], { timeout: 500 })
  const waits = all('op_ring_wait_fd')
  emit(waits[1].cell, FD.READABLE)
  emit(waits[0].cell, FD.READABLE | FD.HANGUP)
  const ready = await promise
  assert.deepEqual(ready, [
    { fd: 5, events: FD.READABLE | FD.HANGUP },
    { fd: 6, events: FD.READABLE },
  ])
})

await test('waitAny timeout resolves empty and timeout 0 checks once', async () => {
  reset()
  const promise = waitAny([7], { timeout: 25 })
  const timer = all('op_ring_timeout').at(-1)
  assert.deepEqual(timer.args, [25])
  emit(timer.cell, -110)
  assert.deepEqual(await promise, [])
  assert.ok(cancelled(all('op_ring_wait_fd').at(-1).op))

  reset()
  const zero = waitAny([7], { timeout: 0 })
  assert.deepEqual(all('op_ring_timeout').at(-1).args, [0])
  emit(all('op_ring_timeout').at(-1).cell, -110)
  assert.deepEqual(await zero, [])
})

await test('waitAny rejects on a failed poll and on abort', async () => {
  reset()
  const failed = waitAny([7], { timeout: 500 })
  const wait = all('op_ring_wait_fd').at(-1)
  emit(wait.cell, -9)
  const error = await rejection(failed)
  assert.equal(error.errno, 9)

  reset()
  const controller = new AbortController()
  const pending = waitAny([7, 8], { timeout: 500, signal: controller.signal })
  controller.abort()
  assert.equal((await rejection(pending)).name, 'AbortError')
  for (const entry of all('op_ring_wait_fd')) assert.ok(cancelled(entry.op))
})

await test('waitAny with no fds resolves immediately or after its timeout', async () => {
  reset()
  assert.deepEqual(await waitAny([]), [])
})
