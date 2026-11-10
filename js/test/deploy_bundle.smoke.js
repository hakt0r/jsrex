import { test, assert } from 'test:runner'
import { DEFAULT_MAX_BYTES, parseBundle } from '../rt/deploy/bundle.js'

const MIB = 1024 * 1024

await test('the default bundle limit fits a compiled program', () => {
  assert.ok(DEFAULT_MAX_BYTES >= 256 * MIB, `DEFAULT_MAX_BYTES is ${DEFAULT_MAX_BYTES}`)
})

await test('an explicit maxBytes still bounds the bundle', async () => {
  const bytes = new Uint8Array(64).fill(1)
  await assert.rejects(() => parseBundle(bytes, { maxBytes: 32 }), /bundle exceeds maxBytes/)
})
