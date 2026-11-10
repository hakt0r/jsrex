// selections — the server's local owner must not appear as an X child window.

import { test, assert } from 'test:runner'
import { test_state } from './x11_server_harness.js'
import { root_window } from 'rt:x11/server/windows.js'
import { install_local_owner, local_owner_window, requestor_window } from 'rt:x11/server/selections.js'

await test('the local selection window is owned by the server but not a root child', () => {
  const state = test_state({ width: 100, height: 100 })
  const clipboard = state.atoms.intern('CLIPBOARD')
  const id = install_local_owner(state, clipboard, 1, () => null)
  assert.equal(requestor_window(state).id, id)
  assert.equal(local_owner_window(state).id, id)
  assert.ok(state.resources.has(id), 'the requestor window exists')
  assert.equal(root_window(state).children.includes(id), false, 'it is hidden from the tree')
})
