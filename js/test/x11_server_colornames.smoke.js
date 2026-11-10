// color-names — the X11 colour database behind AllocNamedColor/LookupColor.

import { test, assert } from 'test:runner'
import { CORE, ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { COLOR_NAMES } from 'rt:x11/server/color-names.js'
import { ROOT_WINDOW } from 'rt:x11/server/state.js'
import { named_body, open_client, request, send, u16, u32 } from './x11_server_harness.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
const RGB16 = (value) => value * 0x101

const colormap_client = () => {
  const { state, client } = open_client()
  const id = client.base | 0x20
  send(state, client, request(CORE.CreateColormap, 0, [...u32(id), ...u32(ROOT_WINDOW), ...u32(0x21)]))
  return { state, client, id }
}

const named = (state, client, id, name) =>
  send(state, client, request(CORE.AllocNamedColor, 0, [...u32(id), ...named_body(name)])).bytes

const lookup = (state, client, id, name) =>
  send(state, client, request(CORE.LookupColor, 0, [...u32(id), ...named_body(name)])).bytes

await test('the table carries the full X11 name set, lowercase and unscaled', () => {
  assert.ok(COLOR_NAMES.size > 700, `expected the full rgb.txt set, got ${COLOR_NAMES.size}`)
  assert.deepEqual(COLOR_NAMES.get('blue2'), [0, 0, 238], 'numbered blue')
  assert.deepEqual(COLOR_NAMES.get('dark slate gray'), [47, 79, 79], 'a spaced name')
  assert.deepEqual(COLOR_NAMES.get('darkslategray'), [47, 79, 79], 'the compact alias')
  assert.deepEqual(COLOR_NAMES.get('aliceblue'), [240, 248, 255], 'a CamelCase name lowercased')
})

await test('AllocNamedColor allocates a numbered xterm colour', () => {
  const { state, client, id } = colormap_client()
  const reply = named(state, client, id, 'blue2')
  const view = view_of(reply)
  assert.equal(reply[0], 1, 'reply type')
  assert.equal(view.getUint32(8, true), 0x0000ee, 'pixel packs 0,0,238')
  assert.equal(view.getUint16(12, true), 0, 'exact red')
  assert.equal(view.getUint16(14, true), 0, 'exact green')
  assert.equal(view.getUint16(16, true), RGB16(238), 'exact blue is 16-bit')
  assert.equal(view.getUint16(18, true), 0, 'visual red')
  assert.equal(view.getUint16(22, true), RGB16(238), 'visual blue')
})

await test('AllocNamedColor accepts a spaced name in any case', () => {
  const { state, client, id } = colormap_client()
  const reply = named(state, client, id, 'Dark Slate Gray')
  const view = view_of(reply)
  assert.equal(reply[0], 1, 'reply type')
  assert.equal(view.getUint16(12, true), RGB16(47), 'red')
  assert.equal(view.getUint16(14, true), RGB16(79), 'green')
  assert.equal(view.getUint16(16, true), RGB16(79), 'blue')
})

await test('LookupColor returns the same colour without allocating', () => {
  const { state, client, id } = colormap_client()
  const reply = lookup(state, client, id, 'yellow3')
  const view = view_of(reply)
  assert.equal(reply[0], 1, 'reply type')
  assert.equal(view.getUint16(8, true), RGB16(205), 'red')
  assert.equal(view.getUint16(10, true), RGB16(205), 'green')
  assert.equal(view.getUint16(12, true), 0, 'blue')
  assert.equal(view.getUint16(14, true), RGB16(205), 'exact red')
})

await test('an unknown name is BadName, not a silent colour', () => {
  const { state, client, id } = colormap_client()
  const reply = named(state, client, id, 'definitely not a colour')
  assert.equal(reply[0], 0, 'error packet')
  assert.equal(reply[1], ERROR.Name, 'BadName')
})
