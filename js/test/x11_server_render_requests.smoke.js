// render requests — gradients, filters and the picture cursor layout.

import { test, assert } from 'test:runner'
import { ROOT_WINDOW } from 'rt:x11/server/state.js'
import { PICT_FORMATS, picture_format } from 'rt:x11/server/pictures.js'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { named_body, open_ext_client as open_client, request, send, u16, u32 } from './x11_server_harness.js'

const WINDOW = 0x200010
const DRAWABLE = 0x200011
const PICTURE = 0x200012
const GRADIENT = 0x200013

const extension_major = (state, client, name) => {
  const reply = send(state, client, request(CORE.QueryExtension, 0, named_body(name))).bytes
  assert.equal(reply[8], 1, `${name} is advertised`)
  return reply[9]
}

const create_window = (state, client) =>
  send(state, client, request(CORE.CreateWindow, 0, [
    ...u32(WINDOW), ...u32(ROOT_WINDOW), ...u16(0), ...u16(0), ...u16(8), ...u16(8),
    ...u16(0), ...u16(1), ...u32(0), ...u32(0),
  ]))

const color = (red, green, blue, alpha) => [...u16(red), ...u16(green), ...u16(blue), ...u16(alpha)]

await test('CreateConicalGradient and SetPictureFilter are accepted, not BadRequest', () => {
  const { state, client } = open_client()
  const render = extension_major(state, client, 'RENDER')
  create_window(state, client)
  const format = picture_format(32).id
  assert.ok(PICT_FORMATS.some((entry) => entry.id === format), 'the ARGB32 pict format is advertised')

  assert.equal(send(state, client, request(render, 4, [...u32(PICTURE), ...u32(WINDOW), ...u32(format), ...u32(0)])), null, 'CreatePicture')
  assert.equal(send(state, client, request(render, 33, [...u32(DRAWABLE), ...color(0, 0, 0, 0xffff)])), null, 'CreateSolidFill')
  assert.equal(send(state, client, request(render, 36, [
    ...u32(GRADIENT), ...u32(8 << 16), ...u32(8 << 16), 0, ...u32(2),
    ...u32(0), ...u32(0x10000),
    ...color(0xffff, 0, 0, 0xffff), ...color(0, 0xffff, 0, 0xffff),
  ])), null, 'CreateConicalGradient')
  assert.equal(send(state, client, request(render, 30, [...u32(GRADIENT), ...u16(4), ...u16(0), 0x67, 0x6f, 0x6f, 0x64])), null, 'SetPictureFilter')

  const reply = send(state, client, request(render, 29, [...u32(WINDOW)])).bytes
  assert.equal(reply[0], 1, 'QueryFilters replies')
  const view = new DataView(reply.buffer, reply.byteOffset, reply.byteLength)
  assert.equal(view.getUint32(8, true), 5, 'five filter names are advertised')
  assert.equal(view.getUint32(12, true), 5, 'and five alias entries')
  const text = new TextDecoder().decode(reply.subarray(44))
  assert.ok(text.includes('nearest') && text.includes('bilinear'), 'the required filters are listed')
})

await test('SetPictureTransform is accepted, not BadRequest', () => {
  const { state, client } = open_client()
  const render = extension_major(state, client, 'RENDER')
  create_window(state, client)
  assert.equal(send(state, client, request(render, 4, [...u32(PICTURE), ...u32(WINDOW), ...u32(picture_format(32).id), ...u32(0)])), null, 'CreatePicture')
  const matrix = [2 << 16, 0, 0, 0, 2 << 16, 0, 0, 0, 0x10000]
  const tail = matrix.flatMap((value) => u32(value >>> 0))
  assert.equal(send(state, client, request(render, 28, [...u32(PICTURE), ...tail])), null, 'SetPictureTransform')
  const picture = state.resources.get(PICTURE)
  assert.equal(picture.transform[0], 2, 'the x scale is kept as a float')
  assert.equal(picture.transform[4], 2, 'the y scale follows')
})

await test('CreateCursor reads source then hotspot, with no trailing mask', () => {
  const { state, client } = open_client()
  const render = extension_major(state, client, 'RENDER')
  create_window(state, client)
  const source = 0x200014
  assert.equal(send(state, client, request(render, 4, [...u32(source), ...u32(WINDOW), ...u32(picture_format(32).id), ...u32(0)])), null)
  assert.equal(send(state, client, request(render, 27, [...u32(0x200015), ...u32(source), ...u16(3), ...u16(4)])), null, 'CreateCursor')
  const cursor = state.resources.get(0x200015)
  assert.equal(cursor.x, 3, 'hotspot x follows the source picture')
  assert.equal(cursor.y, 4, 'hotspot y is the request tail, not a mask id')
})
