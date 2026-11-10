// close-down — RetainPermanent keeps a client's resources after it disconnects.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { add_resource, free_client_resources, free_resource } from 'rt:x11/server/resources.js'
import { open_client, request, send } from './x11_server_harness.js'

const destroy_window = (state, window) => state.resources.delete(window.id)

const pixmap = (state, client, id) => {
  add_resource(state, client, id, { type: 'pixmap', width: 2, height: 2, depth: 24 })
  return state.resources.get(id)
}

const set_close_down_mode = (state, client, mode) => {
  send(state, client, request(CORE.SetCloseDownMode, mode))
  return client.closeDownMode
}

await test('SetCloseDownMode is remembered per client', () => {
  const { state, client } = open_client()
  assert.equal(client.closeDownMode, 0, 'DestroyAll is the default')
  assert.equal(set_close_down_mode(state, client, 1), 1)
  assert.equal(set_close_down_mode(state, client, 2), 2)
})

await test('RetainPermanent keeps an owned pixmap when the client closes', () => {
  const { state, client } = open_client()
  const record = pixmap(state, client, client.base | 0x101)
  set_close_down_mode(state, client, 1)
  client.closed = true
  free_client_resources(state, client, destroy_window)
  assert.equal(state.resources.get(record.id), record, 'the pixmap survives')
  assert.equal(record.owner, 0, 'the retained resource is unowned')
})

await test('RetainTemporary keeps an owned pixmap when the client closes', () => {
  const { state, client } = open_client()
  const record = pixmap(state, client, client.base | 0x102)
  set_close_down_mode(state, client, 2)
  client.closed = true
  free_client_resources(state, client, destroy_window)
  assert.equal(state.resources.get(record.id), record, 'the pixmap survives')
  assert.equal(record.owner, 0)
})

await test('DestroyAll frees the same pixmap on close', () => {
  const { state, client } = open_client()
  const record = pixmap(state, client, client.base | 0x103)
  client.closed = true
  free_client_resources(state, client, destroy_window)
  assert.equal(state.resources.has(record.id), false, 'the pixmap is gone')
})

await test('a retained resource still dies when its live client frees it explicitly', () => {
  const { state, client } = open_client()
  const record = pixmap(state, client, client.base | 0x104)
  set_close_down_mode(state, client, 1)
  assert.equal(free_resource(state, record.id), true)
  assert.equal(state.resources.has(record.id), false, 'explicit FreePixmap is not deferred')
})

await test('the teardown path used by reap keeps a retained pixmap', () => {
  const { state, client } = open_client()
  const record = pixmap(state, client, client.base | 0x105)
  set_close_down_mode(state, client, 1)
  client.closed = true
  assert.equal(free_resource(state, record.id), true)
  assert.equal(state.resources.get(record.id), record, 'free_resource sees a closing owner')
  assert.equal(record.owner, 0)
})

await test('freeing a pixmap clears every window background reference to it', () => {
  const { state, client } = open_client()
  const root = state.resources.get(state.screen.root)
  const record = pixmap(state, client, client.base | 0x107)
  root.attributes.backgroundPixmap = record.id
  root.backgroundSource = record
  root.backgroundState = { pixmap: record.id, pixel: 0 }
  free_resource(state, record.id)
  assert.equal(root.attributes.backgroundPixmap, 0, 'the attribute no longer names a dead pixmap')
  assert.equal(root.backgroundSource, null, 'the cached source is dropped')
  assert.equal(root.backgroundState.pixmap, 0)
})

await test('RetainPermanent keeps windows for the connection teardown path', () => {
  const { state, client } = open_client()
  const id = client.base | 0x106
  add_resource(state, client, id, { type: 'window', parent: 0, children: [], attributes: {} })
  set_close_down_mode(state, client, 1)
  client.closed = true
  free_client_resources(state, client, destroy_window)
  assert.equal(state.resources.has(id), true, 'the window stays registered')
  assert.equal(state.resources.get(id).owner, 0)
})
