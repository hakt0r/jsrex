// xtest — the 8-byte XTestGrabControl request.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { XTEST } from 'rt:x11/server/protocol/xtest.js'
import { named_body, open_ext_client as open_client, request, send } from './x11_server_harness.js'

const extension_major = (state, client) => {
  const reply = send(state, client, request(CORE.QueryExtension, 0, named_body('XTEST'))).bytes
  return reply[9]
}

await test('XTestGrabControl reads the four-byte body and stays silent', () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  assert.equal(send(state, client, request(major, XTEST.GrabControl, [1, 0, 0, 0])), null)
  assert.equal(state.lastError, null)
})
