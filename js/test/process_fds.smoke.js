import { test, assert } from 'test:runner'
import { Command } from '../rt/process.js'

const calls = []
globalThis.core = {
  op(name, ...args) {
    calls.push([name, ...args])
    if (name === 'op_os_status') return Promise.resolve({ code: 0, success: true, signal: null })
    return undefined
  },
}

await test('Command forwards inherited fds to child descriptors 3..N', async () => {
  calls.length = 0
  const result = await new Command('/bin/true', { fds: [7, 8] }).status()
  assert.equal(result.success, true)
  const spec = calls.find((call) => call[0] === 'op_os_status')[1]
  assert.deepEqual(spec.fds, [7, 8])
})

await test('Command rejects invalid inherited fds', () => {
  assert.throws(() => new Command('/bin/true', { fds: [-1] }), /non-negative/)
  assert.throws(() => new Command('/bin/true', { fds: ['x'] }), /non-negative/)
})
