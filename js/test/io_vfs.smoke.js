// rt:io over embedded assets: readFile/stat consult op_core_asset_read first,
// then fall back to the real filesystem for paths the asset table lacks.

import { test, assert } from 'test:runner'
import { readDir, readFile, stat } from '../rt/io.js'

test('rt:io reads embedded assets before falling back to disk', async () => {
  const encoder = new TextEncoder()
  const embedded = encoder.encode('embedded!')
  const disk = encoder.encode('on disk')
  const calls = []

  const asset = (path) => {
    if (path === 'assets/app.txt') return embedded
    return null
  }

  globalThis.core = {
    op: (name, ...args) => {
      calls.push([name, ...args])
      if (name === 'op_core_asset_read') return asset(args[0])
      if (name === 'op_io_read_file') return disk
      if (name === 'op_io_stat') return { size: disk.byteLength, isFile: true, isDir: false }
      if (name === 'op_io_read_dir') return ['app.txt']
      throw new Error(`unexpected op ${name}`)
    },
  }

  assert.deepEqual(await readFile('assets/app.txt'), embedded)
  assert.equal(await readFile('assets/app.txt', { encoding: 'utf8' }), 'embedded!')
  assert.deepEqual(calls.at(-1), ['op_core_asset_read', 'assets/app.txt'])

  assert.deepEqual(await readFile('assets/missing.txt'), disk)
  assert.deepEqual(calls.at(-1), ['op_io_read_file', 'assets/missing.txt'])
  assert.deepEqual(calls.at(-2), ['op_core_asset_read', 'assets/missing.txt'])

  const embeddedInfo = await stat('assets/app.txt')
  assert.equal(embeddedInfo.is_file, true)
  assert.equal(embeddedInfo.is_dir, false)
  assert.equal(embeddedInfo.size, embedded.byteLength)
  assert.equal(calls.at(-1)[0], 'op_core_asset_read')

  const diskInfo = await stat('assets/missing.txt')
  assert.equal(diskInfo.size, disk.byteLength)
  assert.deepEqual(calls.at(-1), ['op_io_stat', 'assets/missing.txt'])

  assert.deepEqual(readDir('assets'), ['app.txt'])
  assert.deepEqual(calls.at(-1), ['op_io_read_dir', 'assets'])
})
