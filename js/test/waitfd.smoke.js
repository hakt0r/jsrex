import { test, assert } from 'test:runner'
import { FD, waitFd } from '../rt/os.js'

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
    submitted.push({ name, op: pair[0], cell: pair[1], args })
    return pair
  },
}

const reset = () => {
  calls.length = 0
  watchers.clear()
  submitted.length = 0
}
const last = (name) => submitted.filter((entry) => entry.name === name).at(-1)
const emit = (cell, value) => { watchers.get(cell).value = value }
const rejection = (promise) => promise.then(() => null, (error) => error)
const cancelled = (op) => calls.some((call) => call[0] === 'op_ring_cancel' && call[1] === op)

await test('waitFd resolves revents, unwatches and exposes poll bits', async () => {
  reset()
  assert.equal(FD.READABLE, 1)
  assert.equal(FD.HANGUP, 16)
  const promise = waitFd(7, FD.READABLE)
  const wait = last('op_ring_wait_fd')
  assert.deepEqual(wait.args, [7, 1, false])
  emit(wait.cell, FD.READABLE | FD.HANGUP)
  assert.equal(await promise, FD.READABLE | FD.HANGUP)
  assert.equal(watchers.size, 0)

  reset()
  const failed = waitFd(7)
  emit(last('op_ring_wait_fd').cell, -9)
  assert.equal((await rejection(failed)).errno, 9)
})

await test('timeout cancels the wait and rejects with TimeoutError', async () => {
  reset()
  const promise = waitFd(7, FD.READABLE, { timeout: 25 })
  const wait = last('op_ring_wait_fd')
  const timer = last('op_ring_timeout')
  assert.deepEqual(timer.args, [25])
  emit(timer.cell, -110)
  assert.equal((await rejection(promise)).name, 'TimeoutError')
  assert.ok(cancelled(wait.op))
})

await test('readiness cancels a timer and abort cancels the wait', async () => {
  reset()
  const ready = waitFd(7, FD.READABLE, { timeout: 1000 })
  const timer = last('op_ring_timeout')
  emit(last('op_ring_wait_fd').cell, FD.READABLE)
  assert.equal(await ready, FD.READABLE)
  assert.ok(cancelled(timer.op))

  reset()
  const controller = new AbortController()
  const pending = waitFd(7, FD.READABLE, { signal: controller.signal })
  const wait = last('op_ring_wait_fd')
  controller.abort()
  assert.equal((await rejection(pending)).name, 'AbortError')
  assert.ok(cancelled(wait.op))
})
