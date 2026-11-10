// ClearArea — a window with no background is left untouched.

import { test, assert } from 'test:runner'
import { ROOT_WINDOW } from 'rt:x11/server/state.js'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { create_client, receive, setup_request, take_output, test_state, request, u16, u32 } from './x11_server_harness.js'

const WINDOW = 0x200010
const CW_BACK_PIXMAP = 1
const CW_BACK_PIXEL = 2

const open = () => {
  const state = test_state({ config: { noauth: true } })
  const fills = []
  state.hooks.render.fill = (...args) => {
    fills.push(args)
    return null
  }
  const client = create_client(state, 0, 'test')
  receive(state, client, setup_request())
  take_output(client)
  return { state, client, fills }
}

const create_window = (state, client, mask, values) =>
  receive(state, client, request(CORE.CreateWindow, 0, [
    ...u32(WINDOW), ...u32(ROOT_WINDOW), ...u16(0), ...u16(0), ...u16(8), ...u16(8),
    ...u16(0), ...u16(1), ...u32(0), ...u32(mask), ...values.flat(),
  ]))

const clear = (state, client) =>
  receive(state, client, request(CORE.ClearArea, 0, [
    ...u32(WINDOW), ...u16(0), ...u16(0), ...u16(8), ...u16(8),
  ]))

await test('ClearArea does not paint a window whose background is None', () => {
  const { state, client, fills } = open()
  create_window(state, client, CW_BACK_PIXMAP, [u32(0)])
  clear(state, client)
  assert.equal(state.resources.get(WINDOW).attributes.backgroundNone, true)
  assert.equal(fills.length, 0)
})

await test('ClearArea paints the background pixel when one is set', () => {
  const { state, client, fills } = open()
  create_window(state, client, CW_BACK_PIXEL, [u32(0x00112233)])
  clear(state, client)
  assert.equal(fills.length, 1)
  assert.equal(fills[0][3], 0x00112233)
})
