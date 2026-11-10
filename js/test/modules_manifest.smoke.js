// The module manifest as the installer reads it: entries, virtual packages and
// the `rt:all` meta specifier. The Rust installer implements the same rules in
// `rt-plugin/src/manifest.rs`; these tests pin the shape both sides agree on.

import { test, assert } from 'test:runner'
import { ALL, expand, parse, render, select } from '../rt/cli/modules/manifest.js'

const TEXT = `# jsrex modules v1
build abc123
package rt:http rt:http/client rt:http/server
rt:http/client librt_client.so 11
rt:http/server librt_server.so 22
rt:systemd librt_systemd.so 33
`

await test('parses entries and package lines', () => {
  const manifest = parse(TEXT)
  assert.equal(manifest.build, 'abc123')
  assert.equal(manifest.entries.length, 3)
  assert.deepEqual(manifest.packages, [
    { name: 'rt:http', members: ['rt:http/client', 'rt:http/server'] },
  ])
})

await test('render writes packages before sorted entries', () => {
  const text = render(parse(TEXT))
  assert.equal(text, TEXT)
})

await test('rt:all names every concrete module', () => {
  assert.deepEqual(expand(parse(TEXT), [ALL]), [
    'rt:http/client',
    'rt:http/server',
    'rt:systemd',
  ])
})

await test('a virtual package names its members', () => {
  const chosen = select(parse(TEXT), ['rt:http'])
  assert.deepEqual(
    chosen.map((entry) => entry.specifier),
    ['rt:http/client', 'rt:http/server'],
  )
})

await test('an empty selection is every module', () => {
  assert.equal(select(parse(TEXT), []).length, 3)
})

await test('an absent specifier is an error', () => {
  assert.throws(() => select(parse(TEXT), ['rt:gpu']), /not provided: rt:gpu/)
})
