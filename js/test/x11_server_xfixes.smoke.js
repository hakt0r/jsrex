// XFIXES regions — count-less rectangle lists, extents, fetch, expand and
// client teardown of server-owned resources.

import { test, assert } from 'test:runner'
import { XFIXES } from 'rt:x11/server/protocol/xfixes.js'
import { CORE, ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { ROOT_COLORMAP, ROOT_WINDOW } from 'rt:x11/server/state.js'
import {
  close_client, create_client, open_ext_client as open_client, receive, request, send,
  setup_request, take_output, test_state, u16, u32, i16,
} from './x11_server_harness.js'

const noop = () => {}
const major = (state) => state.byName.get('XFIXES').major
const region = (state, id) => state.resources.get(id)
const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const rects_body = (rects) =>
  rects.flatMap((box) => [...i16(box.x), ...i16(box.y), ...u16(box.width), ...u16(box.height)])

const create_region = (state, client, id, rects) =>
  send(state, client, request(major(state), XFIXES.CreateRegion, [...u32(id), ...rects_body(rects)]))

const set_region = (state, client, id, rects) =>
  send(state, client, request(major(state), XFIXES.SetRegion, [...u32(id), ...rects_body(rects)]))

const SAMPLES = [
  [],
  [{ x: 1, y: 2, width: 3, height: 4 }],
  [
    { x: 0, y: 0, width: 10, height: 10 },
    { x: -5, y: 7, width: 2, height: 9 },
    { x: 100, y: -100, width: 1, height: 1 },
  ],
]

await test('CreateRegion reads a count-less rectangle list (0, 1 and 3 rects)', () => {
  const { state, client } = open_client()
  SAMPLES.forEach((rects, index) => {
    const id = client.base | (0x10 + index)
    assert.equal(create_region(state, client, id, rects), null, 'CreateRegion has no reply')
    assert.deepEqual(region(state, id).rectangles, rects, `region with ${rects.length} rects`)
  })
})

await test('SetRegion replaces the list and accepts an empty list', () => {
  const { state, client } = open_client()
  const id = client.base | 0x20
  create_region(state, client, id, [{ x: 1, y: 1, width: 2, height: 2 }])
  for (const rects of [SAMPLES[2], SAMPLES[1], SAMPLES[0]]) {
    assert.equal(set_region(state, client, id, rects), null, 'SetRegion has no reply')
    assert.deepEqual(region(state, id).rectangles, rects, `set to ${rects.length} rects`)
  }
})

await test('FetchRegion replies with the extents then the rectangle list', () => {
  const { state, client } = open_client()
  const id = client.base | 0x30
  const rects = [
    { x: 5, y: 6, width: 10, height: 20 },
    { x: 40, y: -4, width: 5, height: 5 },
  ]
  create_region(state, client, id, rects)
  const output = send(state, client, request(major(state), XFIXES.FetchRegion, u32(id)))
  assert.ok(output !== null, 'FetchRegion replies')
  const view = view_of(output.bytes)
  assert.equal(output.bytes[0], 1, 'reply type')
  assert.equal(view.getUint32(4, true), rects.length * 2, 'reply length is two words per rectangle')
  assert.equal(view.getInt16(8, true), 5, 'extents x')
  assert.equal(view.getInt16(10, true), -4, 'extents y')
  assert.equal(view.getUint16(12, true), 40, 'extents width')
  assert.equal(view.getUint16(14, true), 30, 'extents height')
  rects.forEach((box, index) => {
    const at = 32 + index * 8
    assert.equal(view.getInt16(at, true), box.x)
    assert.equal(view.getInt16(at + 2, true), box.y)
    assert.equal(view.getUint16(at + 4, true), box.width)
    assert.equal(view.getUint16(at + 6, true), box.height)
  })
})

await test('RegionExtents writes the source extents into the destination, with no reply', () => {
  const { state, client } = open_client()
  const source = client.base | 0x40
  const destination = client.base | 0x41
  create_region(state, client, source, [
    { x: 5, y: 6, width: 10, height: 20 },
    { x: 40, y: -4, width: 5, height: 5 },
  ])
  create_region(state, client, destination, [{ x: 99, y: 99, width: 1, height: 1 }])
  const body = [...u32(source), ...u32(destination)]
  assert.equal(send(state, client, request(major(state), XFIXES.RegionExtents, body)), null)
  assert.deepEqual(region(state, destination).rectangles, [{ x: 5, y: -4, width: 40, height: 30 }])
})

await test('ExpandRegion applies left, right, top and bottom to the destination', () => {
  const { state, client } = open_client()
  const source = client.base | 0x50
  const destination = client.base | 0x51
  create_region(state, client, source, [{ x: 10, y: 20, width: 30, height: 40 }])
  create_region(state, client, destination, [])
  const body = [...u32(source), ...u32(destination), ...u16(1), ...u16(2), ...u16(3), ...u16(4)]
  assert.equal(send(state, client, request(major(state), XFIXES.ExpandRegion, body)), null)
  assert.deepEqual(region(state, destination).rectangles, [{ x: 9, y: 17, width: 33, height: 47 }])
})

await test('SetGCClipRegion stores the region in the GC clip values and clears it on None', () => {
  const { state, client } = open_client()
  const gc = client.base | 0x60
  const id = client.base | 0x61
  state.resources.set(gc, { type: 'gc', id: gc, owner: client.id, values: {} })
  const rects = [{ x: 0, y: 0, width: 4, height: 4 }]
  create_region(state, client, id, rects)
  const body = [...u32(gc), ...u32(id), ...i16(7), ...i16(9)]
  assert.equal(send(state, client, request(major(state), XFIXES.SetGCClipRegion, body)), null)
  const values = state.resources.get(gc).values
  assert.deepEqual(values.clipRectangles, rects)
  assert.equal(values.clipXOrigin, 7)
  assert.equal(values.clipYOrigin, 9)
  const clear = [...u32(gc), ...u32(0), ...i16(0), ...i16(0)]
  assert.equal(send(state, client, request(major(state), XFIXES.SetGCClipRegion, clear)), null)
  assert.equal(state.resources.get(gc).values.clipRectangles, undefined, 'None removes the clip')
})

await test('SetPictureClipRegion stores the region and its origin in the picture values', () => {
  const { state, client } = open_client()
  const picture = client.base | 0x70
  const id = client.base | 0x71
  state.resources.set(picture, { type: 'picture', id: picture, owner: client.id, values: {} })
  const rects = [{ x: 1, y: 2, width: 3, height: 4 }]
  create_region(state, client, id, rects)
  const body = [...u32(picture), ...u32(id), ...i16(5), ...i16(6)]
  assert.equal(send(state, client, request(major(state), XFIXES.SetPictureClipRegion, body)), null)
  const values = state.resources.get(picture).values
  assert.deepEqual(values.clip, { rectangles: rects })
  assert.equal(values.clipXOrigin, 5)
  assert.equal(values.clipYOrigin, 6)
  assert.equal(values.clipMask, 0)
  const clear = [...u32(picture), ...u32(0), ...i16(0), ...i16(0)]
  assert.equal(send(state, client, request(major(state), XFIXES.SetPictureClipRegion, clear)), null)
  assert.equal(state.resources.get(picture).values.clip, null, 'None removes the clip')
})

await test('ChangeSaveSet records and removes a window in the client save set', () => {
  const { state, client } = open_client()
  const body = (mode, target, map, window) => [mode, target, map, 0, ...u32(window)]
  assert.equal(send(state, client, request(major(state), XFIXES.ChangeSaveSet, body(0, 0, 0, ROOT_WINDOW))), null)
  assert.deepEqual([...client.saveSet.values()], [{ window: ROOT_WINDOW, target: 0, map: 0 }])
  assert.equal(send(state, client, request(major(state), XFIXES.ChangeSaveSet, body(1, 0, 0, ROOT_WINDOW))), null)
  assert.equal(client.saveSet.size, 0, 'Delete removes the member')
})

await test('ChangeSaveSet rejects bad fields and the client window itself', () => {
  const { state, client } = open_client()
  const owned = client.base | 0x80
  const record = { type: 'window', id: owned, owner: client.id, width: 1, height: 1, attributes: {}, children: [] }
  state.resources.set(owned, record)
  const error = send(state, client, request(major(state), XFIXES.ChangeSaveSet, [0, 0, 0, 0, ...u32(owned)]))
  assert.equal(view_of(error.bytes).getUint8(1), ERROR.Match, 'a client-owned window is BadMatch')
  const bad = send(state, client, request(major(state), XFIXES.ChangeSaveSet, [7, 0, 0, 0, ...u32(ROOT_WINDOW)]))
  assert.equal(view_of(bad.bytes).getUint8(1), ERROR.Value, 'an invalid mode is BadValue')
  assert.equal(view_of(bad.bytes).getUint32(4, true), 7, 'the value names the bad field')
})

await test('GetCursorImage replies with the active cursor, position and serial', () => {
  const { state, client } = open_client()
  state.cursor = { width: 2, height: 1, hotspotX: 1, hotspotY: 0 }
  state.cursorPixels = Uint8Array.from([1, 2, 3, 255, 255, 255, 255, 128])
  state.input.pointer = { x: 10, y: 20 }
  const output = send(state, client, request(major(state), XFIXES.GetCursorImage))
  const view = view_of(output.bytes)
  assert.equal(output.bytes.length, 40, '32-byte header plus two ARGB pixels')
  assert.equal(view.getUint32(4, true), 2, 'two words of image')
  assert.equal(view.getInt16(8, true), 10, 'pointer x')
  assert.equal(view.getInt16(10, true), 20, 'pointer y')
  assert.equal(view.getUint16(12, true), 2, 'width')
  assert.equal(view.getUint16(14, true), 1, 'height')
  assert.equal(view.getUint16(16, true), 1, 'xhot')
  assert.equal(view.getUint16(18, true), 0, 'yhot')
  const serial = view.getUint32(20, true)
  assert.ok(serial > 0, 'a serial is assigned')
  assert.equal(view.getUint32(32, true), 0xff030201, 'straight BGRA becomes premultiplied ARGB')
  assert.equal(view.getUint32(36, true), 0x80808080, 'alpha scales the premultiplied channels')
  const again = view_of(send(state, client, request(major(state), XFIXES.GetCursorImage)).bytes)
  assert.equal(again.getUint32(20, true), serial, 'the serial is stable while the cursor is unchanged')
  state.cursor = { width: 2, height: 1, hotspotX: 0, hotspotY: 0 }
  state.cursorPixels = Uint8Array.from([0, 0, 0, 0, 0, 0, 0, 0])
  const changed = view_of(send(state, client, request(major(state), XFIXES.GetCursorImage)).bytes)
  assert.equal(changed.getUint32(20, true), serial + 1, 'changing the cursor bumps the serial')
})

await test('GetCursorImageAndName replies with the image then the name', () => {
  const { state, client } = open_client()
  state.cursor = { width: 2, height: 1, hotspotX: 0, hotspotY: 0, name: 'default' }
  state.cursorPixels = Uint8Array.from([0, 0, 255, 255, 0, 0, 0, 0])
  const output = send(state, client, request(major(state), XFIXES.GetCursorImageAndName))
  const view = view_of(output.bytes)
  assert.equal(output.bytes.length, 48, 'header, two pixels and a padded name')
  assert.equal(view.getUint16(28, true), 7, 'name length')
  assert.notEqual(view.getUint32(24, true), 0, 'name atom')
  assert.equal(view.getUint32(32, true), 0xffff0000, 'first pixel')
  assert.equal(view.getUint32(36, true), 0, 'second pixel')
  assert.equal(new TextDecoder().decode(output.bytes.subarray(40, 47)), 'default')
})

await test('the first client gets id 1 and teardown keeps the server-owned colormap', () => {
  const { state, client } = open_client()
  assert.equal(client.id, 1, 'client ids start at 1')
  assert.equal(client.base, 0x200000, 'first client id base')
  assert.equal(state.resources.get(ROOT_COLORMAP).owner, 0, 'colormap is server-owned')

  close_client(state, client, noop)
  assert.equal(client.closed, true)
  assert.ok(state.resources.has(ROOT_COLORMAP), 'default colormap survives teardown')
  assert.ok(state.resources.has(ROOT_WINDOW), 'root window survives teardown')

  const second = create_client(state, 0, 'second')
  receive(state, second, setup_request())
  take_output(second)
  assert.equal(second.id, 2, 'the next client gets a fresh id')
  assert.equal(second.base, 0x400000, 'the next client gets a fresh id space')

  const output = send(state, second, request(CORE.QueryColors, 0, [...u32(ROOT_COLORMAP), ...u32(0xffffff)]))
  assert.ok(output !== null, 'QueryColors replies')
  assert.equal(output.bytes[0], 1, 'QueryColors gets a reply, not BadColor')
  assert.equal(view_of(output.bytes).getUint16(8, true), 1, 'one colour returned')
})

await test('create_client skips an id of zero and still yields the first id space', () => {
  const state = test_state({ config: { noauth: true } })
  state.nextClientId = 0
  const client = create_client(state, 0, 'zero')
  assert.equal(client.id, 1, 'id zero is never assigned')
  assert.equal(client.base, 0x200000, 'the first id space is preserved')
})
