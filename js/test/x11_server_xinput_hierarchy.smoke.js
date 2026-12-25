// xinput-hierarchy — XIChangeHierarchy masters and slave attachment.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { XINPUT, XINPUT_ERROR, XINPUT_HIERARCHY } from 'rt:x11/server/protocol/xinput.js'
import { named_body, open_ext_client as open_client, request, send, u16 } from './x11_server_harness.js'

const encoder = new TextEncoder()
const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const extension_major = (state, client) => {
  const reply = send(state, client, request(CORE.QueryExtension, 0, named_body('XInputExtension'))).bytes
  return reply[9]
}

const add_master = (name) => {
  const bytes = [...encoder.encode(name)]
  const words = Math.ceil((8 + bytes.length) / 4)
  const padding = words * 4 - 8 - bytes.length
  return [...u16(XINPUT_HIERARCHY.AddMaster), ...u16(words), ...u16(bytes.length), 0, 1,
    ...bytes, ...new Array(padding).fill(0)]
}

const remove_master = (id, mode = XINPUT_HIERARCHY.Floating, target = 0) =>
  [...u16(XINPUT_HIERARCHY.RemoveMaster), ...u16(3), ...u16(id), ...u16(mode), ...u16(target), 0, 0]

const attach_slave = (id, master) =>
  [...u16(XINPUT_HIERARCHY.AttachSlave), ...u16(2), ...u16(id), ...u16(master)]

const detach_slave = (id) =>
  [...u16(XINPUT_HIERARCHY.DetachSlave), ...u16(2), ...u16(id), 0, 0]

const hierarchy = (changes) => [...u16(changes.length), 0, 0, ...changes.flat()]

const query_device = (state, client, major, id) => {
  const reply = send(state, client, request(major, XINPUT.XIQueryDevice, [...u16(id), 0, 0])).bytes
  const view = view_of(reply)
  const nameLength = view.getUint16(40, true)
  return {
    count: view.getUint16(8, true),
    id: view.getUint16(32, true),
    use: view.getUint16(34, true),
    attachment: view.getUint16(36, true),
    name: new TextDecoder().decode(reply.subarray(44, 44 + nameLength)),
  }
}

await test('AddMaster creates a pointer/keyboard pair that queries back', () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  assert.equal(send(state, client, request(major, XINPUT.XIChangeHierarchy, hierarchy([add_master('seat A')]))), null)

  const pointer = query_device(state, client, major, 6)
  assert.deepEqual([pointer.id, pointer.use, pointer.name], [6, 1, 'seat A'], 'the pointer master is device 6')
  const keyboard = query_device(state, client, major, 7)
  assert.deepEqual([keyboard.id, keyboard.use, keyboard.name], [7, 2, 'seat A'], 'the keyboard master is device 7')
})

await test('AttachSlave moves a slave and DetachSlave floats it', () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  send(state, client, request(major, XINPUT.XIChangeHierarchy, hierarchy([add_master('seat B')])))
  send(state, client, request(major, XINPUT.XIChangeHierarchy, hierarchy([attach_slave(4, 6)])))
  assert.equal(query_device(state, client, major, 4).attachment, 6, 'the evdev pointer follows the new master')
  send(state, client, request(major, XINPUT.XIChangeHierarchy, hierarchy([detach_slave(4)])))
  assert.equal(query_device(state, client, major, 4).attachment, 0, 'the slave floats')
})

await test('RemoveMaster detaches its slaves and drops the master', () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  send(state, client, request(major, XINPUT.XIChangeHierarchy, hierarchy([add_master('seat C'), attach_slave(4, 6)])))
  send(state, client, request(major, XINPUT.XIChangeHierarchy, hierarchy([remove_master(6)])))
  assert.equal(query_device(state, client, major, 4).attachment, 0, 'the slave no longer points at a removed master')
  assert.equal(state.input.devices.length, 4, 'both halves of the master pair are gone')
})

await test('Removing a core master is a BadDevice extension error', () => {
  const { state, client } = open_client()
  const major = extension_major(state, client)
  const reply = send(state, client, request(major, XINPUT.XIChangeHierarchy, hierarchy([remove_master(2)]))).bytes
  const first = state.byName.get('XInputExtension').firstError
  assert.equal(reply[0], 0, 'error packet')
  assert.equal(reply[1], first + XINPUT_ERROR.BadDevice, 'BadDevice')
})
