// XFIXES regions — count-less rectangle lists, extents, fetch, expand and
// client teardown of server-owned resources.

import { test, assert } from 'test:runner'
import { XFIXES } from 'rt:x11/server/protocol/xfixes.js'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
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

await test('SetGCClipRegion reads gc, region then the origins', () => {
  const { state, client } = open_client()
  const gc = client.base | 0x60
  const id = client.base | 0x61
  state.resources.set(gc, { type: 'gc', id: gc, owner: client.id, values: {} })
  const rects = [{ x: 0, y: 0, width: 4, height: 4 }]
  create_region(state, client, id, rects)
  const body = [...u32(gc), ...u32(id), ...i16(7), ...i16(9)]
  assert.equal(send(state, client, request(major(state), XFIXES.SetGCClipRegion, body)), null)
  assert.deepEqual(state.resources.get(gc).clip, { xOrigin: 7, yOrigin: 9, rectangles: rects })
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
