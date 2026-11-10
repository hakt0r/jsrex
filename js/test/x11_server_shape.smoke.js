// shape — SHAPE rectangle lists and the GetRectangles reply layout.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { SHAPE, SHAPE_KIND, SHAPE_OP } from 'rt:x11/server/protocol/shape.js'
import { named_body, open_ext_client as open_client, request, send, u16, u32, i16 } from './x11_server_harness.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const extension_major = (state, client) => {
  const reply = send(state, client, request(CORE.QueryExtension, 0, named_body('SHAPE'))).bytes
  return reply[9]
}

const create_window = (state, client, id) =>
  send(state, client, request(CORE.CreateWindow, 24, [
    ...u32(id), ...u32(state.screen.root),
    ...i16(0), ...i16(0), ...u16(100), ...u16(100),
    ...u16(0), ...u16(1), ...u32(0), ...u32(0),
  ]))

const rectangles = (major, op, kind, window, rects) =>
  request(major, SHAPE.Rectangles, [
    op, kind, 0, 0,
    ...u32(window),
    ...i16(0), ...i16(0),
    ...rects.flatMap(([x, y, width, height]) => [...i16(x), ...i16(y), ...u16(width), ...u16(height)]),
  ])

const ask = (state, client, major, kind, window) =>
  send(state, client, request(major, SHAPE.GetRectangles, [...u32(window), kind, 0, 0, 0])).bytes

const open_shape = () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  const window = client.base | 1
  create_window(state, client, window)
  return { state, client, major, window }
}

const first_rect = (reply) => {
  const view = view_of(reply)
  return [view.getInt16(32, true), view.getInt16(34, true), view.getUint16(36, true), view.getUint16(38, true)]
}

await test('ShapeRectangles takes its rectangle list from the request length', () => {
  const { state, client, major, window } = open_shape()
  assert.equal(send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[0, 0, 50, 50], [50, 50, 50, 50]])), null)

  const reply = ask(state, client, major, SHAPE_KIND.Bounding, window)
  assert.equal(reply[1], 0, 'the reply reports unsorted ordering')
  assert.equal(view_of(reply).getUint32(8, true), 2, 'the u32 count sees both rectangles')
  assert.deepEqual(first_rect(reply), [0, 0, 50, 50])
})

await test('ShapeRectangles with an empty list clears the shape instead of erroring', () => {
  const { state, client, major, window } = open_shape()
  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[0, 0, 50, 50]]))

  assert.equal(send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [])), null)
  assert.equal(view_of(ask(state, client, major, SHAPE_KIND.Bounding, window)).getUint32(8, true), 0)
})

await test('ShapeRectangles unions into the stored shape', () => {
  const { state, client, major, window } = open_shape()
  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[0, 0, 10, 10]]))
  send(state, client, rectangles(major, SHAPE_OP.Union, SHAPE_KIND.Bounding, window, [[10, 10, 10, 10]]))

  assert.equal(view_of(ask(state, client, major, SHAPE_KIND.Bounding, window)).getUint32(8, true), 2)
})
