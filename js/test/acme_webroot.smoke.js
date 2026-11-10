// The HTTP-01 webroot provider writes exactly the path the gateway's :80 front
// already serves, and removes it again. The native io ops are mocked.

import { test, assert } from 'test:runner'
import { webrootProvider } from '../rt/acme/challenge.js'

const calls = []
globalThis.core = { op: (name, ...args) => calls.push([name, ...args]) }

test('writes and removes the challenge file', async () => {
  const provider = webrootProvider('/srv/acme/')
  await provider.present({ token: 'tok', key: 'tok.thumb' })
  await provider.cleanup({ token: 'tok' })

  const dir = '/srv/acme/.well-known/acme-challenge'
  assert.deepEqual(calls[0], ['op_io_mkdir', dir])
  assert.deepEqual(calls[1].slice(0, 2), ['op_io_write_file', `${dir}/tok`])
  assert.equal(new TextDecoder().decode(calls[1][2]), 'tok.thumb')
  assert.deepEqual(calls[2].slice(0, 2), ['op_io_remove', `${dir}/tok`])
})
