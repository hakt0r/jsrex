// shape — SHAPE rectangle lists, masks, events and the GetRectangles layout.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { SHAPE, SHAPE_KIND, SHAPE_OP } from 'rt:x11/server/protocol/shape.js'
import { XFIXES } from 'rt:x11/server/protocol/xfixes.js'
import {
  create_client, named_body, open_ext_client as open_client, request, send, u16, u32, i16,
} from './x11_server_harness.js'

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

const rectangles_at = (major, op, kind, window, x, y, rects) =>
  request(major, SHAPE.Rectangles, [
    op, kind, 0, 0,
    ...u32(window),
    ...i16(x), ...i16(y),
    ...rects.flatMap(([rx, ry, width, height]) => [...i16(rx), ...i16(ry), ...u16(width), ...u16(height)]),
  ])

const rectangles = (major, op, kind, window, rects) => rectangles_at(major, op, kind, window, 0, 0, rects)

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

const rects_of = (reply) => {
  const view = view_of(reply)
  const count = view.getUint32(8, true)
  const out = []
  for (let index = 0; index < count; index++) {
    const at = 32 + index * 8
    out.push([view.getInt16(at, true), view.getInt16(at + 2, true), view.getUint16(at + 4, true), view.getUint16(at + 6, true)])
  }
  return out
}

const rect_count = (state, client, major, kind, window) => view_of(ask(state, client, major, kind, window)).getUint32(8, true)

const create_pixmap = (state, client, id, depth, width, height) =>
  send(state, client, request(CORE.CreatePixmap, depth, [
    ...u32(id), ...u32(state.screen.root), ...u16(width), ...u16(height),
  ]))

const create_gc = (state, client, id, drawable) =>
  send(state, client, request(CORE.CreateGC, 0, [...u32(id), ...u32(drawable), ...u32(0)]))

const put_bitmap = (state, client, drawable, gc, width, height, leftPad, bytes) =>
  send(state, client, request(CORE.PutImage, 0, [
    ...u32(drawable), ...u32(gc), ...u16(width), ...u16(height), ...i16(0), ...i16(0),
    leftPad, 1, 0, 0, ...bytes,
  ]))

const mask = (major, op, kind, window, x, y, source) =>
  request(major, SHAPE.Mask, [
    op, kind, 0, 0, ...u32(window), ...i16(x), ...i16(y), ...u32(source),
  ])

const combine = (major, op, destination, sourceKind, window, x, y, source) =>
  request(major, SHAPE.Combine, [
    op, destination, sourceKind, 0, ...u32(window), ...i16(x), ...i16(y), ...u32(source),
  ])

const offset = (major, kind, window, x, y) =>
  request(major, SHAPE.Offset, [kind, 0, 0, 0, ...u32(window), ...i16(x), ...i16(y)])

const select_input = (major, window, enable) =>
  request(major, SHAPE.SelectInput, [...u32(window), enable ? 1 : 0, 0, 0, 0])

const watcher_of = (state) => {
  const watcher = create_client(state, 0, 'watcher')
  watcher.setupDone = true
  return watcher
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

await test('ShapeMask converts depth-1 bitmap bits into offset rectangles', () => {
  const { state, client, major, window } = open_shape()
  const pixmap = client.base | 2
  const gc = client.base | 3
  create_pixmap(state, client, pixmap, 1, 2, 2)
  create_gc(state, client, gc, pixmap)
  put_bitmap(state, client, pixmap, gc, 2, 2, 0, [0x03, 0, 0, 0, 0x03, 0, 0, 0])
  assert.equal(send(state, client, mask(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, 1, 2, pixmap)), null)

  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [[1, 2, 2, 2]])
})

await test('ShapeMask honours leftPad and clips to the window bounds', () => {
  const { state, client, major, window } = open_shape()
  const pixmap = client.base | 4
  const gc = client.base | 5
  create_pixmap(state, client, pixmap, 1, 5, 3)
  create_gc(state, client, gc, pixmap)
  put_bitmap(state, client, pixmap, gc, 5, 3, 3, [0x78, 0, 0, 0, 0x30, 0, 0, 0, 0x60, 0, 0, 0])
  send(state, client, mask(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, 4, 1, pixmap))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [
    [4, 1, 4, 1], [5,2, 2, 1], [6, 3, 2, 1],
  ])

  const small = client.base | 6
  create_window(state, client, small)
  send(state, client, request(CORE.ConfigureWindow, 0, [
    ...u32(small), ...u16(12), 0, 0, ...u32(4), ...u32(4),
  ]))
  const bits = client.base | 7
  const bits_gc = client.base | 8
  create_pixmap(state, client, bits, 1, 2, 2)
  create_gc(state, client, bits_gc, bits)
  put_bitmap(state, client, bits, bits_gc, 2, 2, 0, [0x03, 0, 0, 0, 0x03, 0, 0, 0])
  send(state, client, mask(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, small, 3, 3, bits))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, small)), [[3, 3, 1, 1]])
})

await test('ShapeMask with an empty bit list yields an empty shape', () => {
  const { state, client, major, window } = open_shape()
  const pixmap = client.base | 9
  const gc = client.base | 10
  create_pixmap(state, client, pixmap, 1, 4, 4)
  create_gc(state, client, gc, pixmap)
  send(state, client, mask(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, 0, 0, pixmap))
  assert.equal(rect_count(state, client, major, SHAPE_KIND.Bounding, window), 0)
})

await test('ShapeMask with a None source removes the explicit shape', () => {
  const { state, client, major, window } = open_shape()
  const watcher = watcher_of(state)
  send(state, watcher, select_input(major, window, true))
  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[2, 3, 10, 20]]))
  watcher.out.length = 0
  send(state, client, mask(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, 0, 0, 0))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [[0, 0, 100, 100]])
  const reply = send(state, client, request(major, SHAPE.QueryExtents, u32(window))).bytes
  assert.deepEqual([reply[8], reply[9]], [0, 0], 'the bounding flag clears')
  const event = watcher.out.find((bytes) => bytes[0] === 64)
  assert.ok(event !== undefined, 'removal notifies ShapeNotify')
  assert.equal(event[20], 0, 'shaped is false')
  watcher.out.length = 0
  send(state, client, mask(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, 0, 0, 0))
  assert.equal(watcher.out.length, 0, 'removing an absent shape is a no-op')
})

await test('ShapeCombine translates the source shape and ShapeOffset moves the destination', () => {
  const { state, client, major, window } = open_shape()
  const source = client.base | 11
  create_window(state, client, source)
  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, source, [[1, 2, 10, 11]]))
  send(state, client, combine(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, SHAPE_KIND.Bounding, window, 4, 5, source))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [[5, 7, 10, 11]])

  send(state, client, offset(major, SHAPE_KIND.Bounding, window, 2, 3))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [[7, 10, 10, 11]])
})

await test('ShapeCombine uses the source default shape and Invert uses the window bounds', () => {
  const { state, client, major, window } = open_shape()
  const source = client.base | 12
  create_window(state, client, source)
  send(state, client, combine(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, SHAPE_KIND.Bounding, window, 1, 1, source))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [[1, 1, 100, 100]])

  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[0, 0, 10, 10]]))
  send(state, client, rectangles(major, SHAPE_OP.Invert, SHAPE_KIND.Bounding, window, [[0, 0, 4, 4]]))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [
    [0, 4, 100, 96], [4, 0, 96, 4],
  ])
})

await test('ShapeQueryExtents reports explicit flags and default extents', () => {
  const { state, client, major, window } = open_shape()
  const blank = send(state, client, request(major, SHAPE.QueryExtents, u32(window))).bytes
  assert.deepEqual([blank[8], blank[9]], [0, 0], 'an unshaped window has no flags')
  assert.deepEqual([view_of(blank).getInt16(12, true), view_of(blank).getInt16(14, true),
    view_of(blank).getUint16(16, true), view_of(blank).getUint16(18, true)], [0, 0, 100, 100])
  assert.deepEqual([view_of(blank).getInt16(20, true), view_of(blank).getInt16(22, true),
    view_of(blank).getUint16(24, true), view_of(blank).getUint16(26, true)], [0, 0, 100, 100])

  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[1, 2, 30, 40]]))
  const shaped = send(state, client, request(major, SHAPE.QueryExtents, u32(window))).bytes
  const view = view_of(shaped)
  assert.deepEqual([shaped[8], shaped[9]], [1, 0], 'only the bounding flag is set')
  assert.deepEqual([view.getInt16(12, true), view.getInt16(14, true),
    view.getUint16(16, true), view.getUint16(18, true)], [1, 2, 30, 40])
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Input, window)), [[1, 2, 30, 40]],
    'input falls back to the bounding shape')

  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Input, window, []))
  assert.equal(rect_count(state, client, major, SHAPE_KIND.Input, window), 0, 'explicit empty input stays empty')
  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Clip, window, [[0, 0, 5, 5]]))
  const clipped = send(state, client, request(major, SHAPE.QueryExtents, u32(window))).bytes
  assert.deepEqual([clipped[8], clipped[9]], [1, 1], 'both flags are set')
})

await test('ShapeQueryExtents includes the border in the default bounding shape', () => {
  const { state, client, major } = open_shape()
  const bordered = client.base | 13
  send(state, client, request(CORE.CreateWindow, 0, [
    ...u32(bordered), ...u32(state.screen.root),
    ...i16(0), ...i16(0), ...u16(20), ...u16(10),
    ...u16(2), ...u16(1), ...u32(0), ...u32(0),
  ]))
  const reply = send(state, client, request(major, SHAPE.QueryExtents, u32(bordered))).bytes
  const view = view_of(reply)
  assert.deepEqual([reply[8], reply[9]], [0, 0], 'still default')
  assert.deepEqual([view.getInt16(12, true), view.getInt16(14, true),
    view.getUint16(16, true), view.getUint16(18, true)], [-2, -2, 24, 14], 'outer box')
  assert.deepEqual([view.getInt16(20, true), view.getInt16(22, true),
    view.getUint16(24, true), view.getUint16(26, true)], [0, 0, 20, 10], 'content clip')
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, bordered)), [[-2, -2, 24, 14]])
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Clip, bordered)), [[0, 0, 20, 10]])
})

await test('ShapeOffset ignores an unset shape and ShapeMask rejects a non-bitmap source', () => {
  const { state, client, major, window } = open_shape()
  send(state, client, offset(major, SHAPE_KIND.Bounding, window, 4, 5))
  assert.equal(rect_count(state, client, major, SHAPE_KIND.Bounding, window), 1)
  const error = send(state, client, mask(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, 0, 0, window))
  assert.ok(error !== null, 'a non-pixmap source errors')
})

await test('ShapeNotify reaches selecting clients with the wire layout', () => {
  const { state, client, major, window } = open_shape()
  const watcher = watcher_of(state)
  send(state, watcher, select_input(major, window, true))
  const enabled = send(state, watcher, request(major, SHAPE.InputSelected, u32(window))).bytes
  assert.equal(enabled[1], 1, 'InputSelected is the reply data byte')

  assert.equal(send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[2, 3, 10, 20]])), null)
  assert.equal(watcher.out.length, 1, 'the selecting client receives one event')
  const event = watcher.out[0]
  const view = view_of(event)
  assert.equal(event.length, 32, 'ShapeNotify is one packed word block')
  assert.equal(event[0], 64, 'event base is firstEvent + Notify')
  assert.equal(event[1], SHAPE_KIND.Bounding, 'kind')
  assert.equal(view.getUint32(4, true), window, 'window')
  assert.equal(view.getInt16(8, true), 2, 'x')
  assert.equal(view.getInt16(10, true), 3, 'y')
  assert.equal(view.getUint16(12, true), 10, 'width')
  assert.equal(view.getUint16(14, true), 20, 'height')
  assert.equal(view.getUint8(20), 1, 'shaped')

  send(state, watcher, select_input(major, window, false))
  const disabled = send(state, watcher, request(major, SHAPE.InputSelected, u32(window))).bytes
  assert.equal(disabled[1], 0, 'InputSelected clears')
  watcher.out.length = 0
  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, [[0, 0, 5, 5]]))
  assert.equal(watcher.out.length, 0, 'disabled selection receives nothing')
})

await test('ShapeNotify carries shaped=1 with zero extents for an explicit empty shape', () => {
  const { state, client, major, window } = open_shape()
  const watcher = watcher_of(state)
  send(state, watcher, select_input(major, window, true))
  send(state, client, rectangles(major, SHAPE_OP.Set, SHAPE_KIND.Bounding, window, []))
  const event = watcher.out.find((bytes) => bytes[0] === 64)
  assert.ok(event !== undefined, 'event emitted')
  assert.equal(event[20], 1, 'the shape is defined')
  assert.deepEqual([view_of(event).getInt16(8, true), view_of(event).getInt16(10, true),
    view_of(event).getUint16(12, true), view_of(event).getUint16(14, true)], [0, 0, 0, 0])
})

await test('XFixes SetWindowShapeRegion feeds the shared shape model', () => {
  const { state, client, major, window } = open_shape()
  const xfixes = send(state, client, request(CORE.QueryExtension, 0, named_body('XFIXES'))).bytes[9]
  const region = client.base | 14
  const watcher = watcher_of(state)
  send(state, watcher, select_input(major, window, true))
  send(state, client, request(xfixes, XFIXES.CreateRegion, [
    ...u32(region), ...i16(1), ...i16(2), ...u16(8), ...u16(9),
  ]))
  send(state, client, request(xfixes, XFIXES.SetWindowShapeRegion, [
    ...u32(window), SHAPE_KIND.Bounding, 0, 0, 0, ...i16(3), ...i16(4), ...u32(region),
  ]))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [[4, 6, 8, 9]])
  const event = watcher.out.find((bytes) => bytes[0] === 64)
  assert.ok(event !== undefined, 'XFixes shape changes notify SHAPE selectors')
  assert.equal(view_of(event).getUint32(4, true), window)

  send(state, client, request(xfixes, XFIXES.SetWindowShapeRegion, [
    ...u32(window), SHAPE_KIND.Bounding, 0, 0, 0, ...i16(0), ...i16(0), ...u32(0),
  ]))
  assert.deepEqual(rects_of(ask(state, client, major, SHAPE_KIND.Bounding, window)), [[0, 0, 100, 100]],
    'a None region restores the default shape')
})
