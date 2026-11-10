// Smoke test for rt:compile's JS builder. The native op is mocked; this checks
// path normalization, blob/file/dir collection and the flat payload handoff.

import { test, assert } from 'test:runner'
import { addBlob, addDir, addFile, compile, readBlob, readText, reset } from '../rt/compile.js'

test('compile collects files and hands off a flat payload', async () => {
  let call = null
  const source = new TextEncoder().encode('hello')
  globalThis.core = {
    op: (name, ...args) => {
      if (name === 'op_core_asset_read') return source
      call = [name, ...args]
      return 'out/app'
    },
  }

  reset()
  await addFile('main.mjs', new Blob(['export {}']))
  await addBlob('data.txt', 'hello')
  await addDir('lib', new Map([
    ['a.mjs', 'export const a = 1'],
    ['sub', new Map([['b.mjs', 'export const b = 2']])],
  ]))

  const output = await compile({ entry: 'main.mjs', out: 'out/app', importMap: { imports: {} } })
  assert.equal(output, 'out/app')
  assert.equal(call[0], 'op_core_compile_bundle')
  assert.deepEqual(call[1], ['main.mjs', 'data.txt', 'lib/a.mjs', 'lib/sub/b.mjs'])
  assert.equal(call[2].reduce((sum, length) => sum + length, 0), call[6].length)
  assert.equal(call[3], 'main.mjs')
  assert.equal(call[4], 'out/app')
  assert.equal(call[5], '{"imports":{}}')
  assert.equal(new TextDecoder().decode(call[6].slice(0, 14)), 'export {}hello')
  assert.equal(await readText('data.txt'), 'hello')
  assert.deepEqual(await readBlob('data.txt'), source)

  await assert.rejects(addBlob('../escape', 'x'), /escapes the root/)
  await assert.rejects(compile({ entry: 'missing.mjs' }), /was not added/)
})
