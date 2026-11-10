// xinput-properties — XI2 device property requests on the wire.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { XINPUT } from 'rt:x11/server/protocol/xinput.js'
import { named_body, open_ext_client as open_client, request, send, u16, u32 } from './x11_server_harness.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const extension_major = (state, client) => {
  const reply = send(state, client, request(CORE.QueryExtension, 0, named_body('XInputExtension'))).bytes
  return reply[9]
}

const the_atom = (state, client, name) => view_of(send(state, client, request(CORE.InternAtom, 0, named_body(name))).bytes).getUint32(8, true)

const change_property = (major, deviceid, mode, format, property, type, items, data) =>
  request(major, XINPUT.XIChangeProperty, [
    ...u16(deviceid), mode, format,
    ...u32(property), ...u32(type), ...u32(items),
    ...data,
  ])

const get_property = (major, deviceid, property, type, offset = 0, length = 0) =>
  request(major, XINPUT.XIGetProperty, [
    ...u16(deviceid), 0, 0,
    ...u32(property), ...u32(type), ...u32(offset), ...u32(length),
  ])

await test('XIGetProperty reads the delete byte and the four trailing words', () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  const property = the_atom(state, client, 'DEVICE_LABEL')
  const type = the_atom(state, client, 'STRING')

  assert.equal(send(state, client, change_property(major, 2, 0, 8, property, type, 4, [...u32(0x44414249)])), null)
  const reply = send(state, client, get_property(major, 2, property, type)).bytes
  assert.equal(view_of(reply).getUint32(16, true), 4, 'the reply carries four bytes of data')
  assert.equal(view_of(reply).getUint32(12, true), 0, 'nothing follows the value')
  assert.equal(state.lastError, null)
})

await test('XIChangeProperty with no items does not read past the request', () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  const property = the_atom(state, client, 'DEVICE_LABEL')
  const type = the_atom(state, client, 'STRING')

  assert.equal(send(state, client, change_property(major, 2, 0, 8, property, type, 0, [])), null)
  assert.equal(state.lastError, null)
})
