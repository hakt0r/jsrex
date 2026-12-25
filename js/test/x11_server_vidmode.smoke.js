// XFree86-VidModeExtension — version probe, active mode line, mode list,
// gamma storage, permissions and unknown-minor errors.

import { test, assert } from 'test:runner'
import { VIDMODE } from 'rt:x11/server/protocol/vidmode.js'
import { CORE, ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { open_ext_client as open_client, request, send, u16, u32 } from './x11_server_harness.js'

const MODE = Object.freeze({
  hdisplay: 1280,
  vdisplay: 720,
  hsyncStart: 1368,
  hsyncEnd: 1432,
  htotal: 1650,
  hskew: 0,
  vsyncStart: 723,
  vsyncEnd: 727,
  vtotal: 750,
  clock: 74250,
  vrefresh: 60,
  flags: 0,
})

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
const major = (state) => state.byName.get('XFree86-VidModeExtension').major

const open = () => {
  const opened = open_client()
  opened.state.hooks.ext.vidmode = { mode: () => MODE }
  return opened
}

await test('QueryVersion replies 2.2 in the first four body bytes', () => {
  const { state, client } = open()
  const bytes = send(state, client, request(major(state), VIDMODE.QueryVersion)).bytes
  const view = view_of(bytes)
  assert.equal(bytes.length, 32, 'query version is one 32-byte slot')
  assert.equal(bytes[0], 1, 'reply type')
  assert.equal(view.getUint16(8, true), 2, 'major version')
  assert.equal(view.getUint16(10, true), 2, 'minor version')
})

await test('GetModeLine replies the 52-byte v2 mode line', () => {
  const { state, client } = open()
  const bytes = send(state, client, request(major(state), VIDMODE.GetModeLine, [...u16(0), ...u16(0)])).bytes
  const view = view_of(bytes)
  assert.equal(bytes.length, 52, 'v2 mode line reply size')
  assert.equal(view.getUint32(4, true), 5, 'twenty payload bytes')
  assert.equal(view.getUint32(8, true), 74250, 'dotclock in kHz')
  assert.equal(view.getUint16(12, true), 1280, 'hdisplay')
  assert.equal(view.getUint16(14, true), 1368, 'hsyncstart')
  assert.equal(view.getUint16(16, true), 1432, 'hsyncend')
  assert.equal(view.getUint16(18, true), 1650, 'htotal')
  assert.equal(view.getUint16(20, true), 0, 'hskew')
  assert.equal(view.getUint16(22, true), 720, 'vdisplay')
  assert.equal(view.getUint16(24, true), 723, 'vsyncstart')
  assert.equal(view.getUint16(26, true), 727, 'vsyncend')
  assert.equal(view.getUint16(28, true), 750, 'vtotal')
  assert.equal(view.getUint32(32, true), 0, 'flags')
  assert.equal(view.getUint32(48, true), 0, 'privsize')
})

await test('GetModeLine derives dotclock when the backend mode has no clock', () => {
  const { state, client } = open()
  state.hooks.ext.vidmode = { mode: () => ({ hdisplay: 1280, vdisplay: 720, vrefresh: 60 }) }
  const bytes = send(state, client, request(major(state), VIDMODE.GetModeLine, [...u16(0), ...u16(0)])).bytes
  const view = view_of(bytes)
  assert.equal(view.getUint32(8, true), 65664, '1440 * 760 * 60 / 1000')
  assert.equal(view.getUint16(18, true), 1440, 'default htotal')
  assert.equal(view.getUint16(28, true), 760, 'default vtotal')
})

await test('GetAllModeLines replies the active mode in a v2 mode record', () => {
  const { state, client } = open()
  const bytes = send(state, client, request(major(state), VIDMODE.GetAllModeLines, [...u16(0), ...u16(0)])).bytes
  const view = view_of(bytes)
  assert.equal(bytes.length, 80, '32-byte header plus one 48-byte record')
  assert.equal(view.getUint32(4, true), 12, 'payload in 4-byte units')
  assert.equal(view.getUint32(8, true), 1, 'one mode')
  assert.equal(view.getUint32(32, true), 74250, 'mode record dotclock')
  assert.equal(view.getUint16(36, true), 1280, 'mode record hdisplay')
  assert.equal(view.getUint32(44, true), 0, 'mode record hskew is a CARD32')
  assert.equal(view.getUint16(48, true), 720, 'mode record vdisplay')
  assert.equal(view.getUint32(60, true), 0, 'mode record flags')
})

await test('GetPermissions grants read and local write', () => {
  const { state, client } = open()
  const bytes = send(state, client, request(major(state), VIDMODE.GetPermissions, [...u16(0), ...u16(0)])).bytes
  assert.equal(view_of(bytes).getUint32(8, true), 3, 'read and write')
})

await test('SetGamma stores the values and GetGamma echoes them', () => {
  const { state, client } = open()
  const set = request(major(state), VIDMODE.SetGamma, [
    ...u16(0), ...u16(0), ...u32(12000), ...u32(10000), ...u32(8000), ...u32(0), ...u32(0), ...u32(0),
  ])
  assert.equal(send(state, client, set), null, 'SetGamma has no reply')
  const bytes = send(state, client, request(major(state), VIDMODE.GetGamma, [
    ...u16(0), ...u16(0), ...u32(0), ...u32(0), ...u32(0), ...u32(0), ...u32(0), ...u32(0),
  ])).bytes
  const view = view_of(bytes)
  assert.equal(view.getUint32(8, true), 12000, 'red')
  assert.equal(view.getUint32(12, true), 10000, 'green')
  assert.equal(view.getUint32(16, true), 8000, 'blue')
})

await test('SetClientVersion stores the client version and SwitchMode accepts a screen', () => {
  const { state, client } = open()
  assert.equal(send(state, client, request(major(state), VIDMODE.SetClientVersion, [...u16(2), ...u16(2)])), null)
  assert.deepEqual(client.vidmodeVersion, { major: 2, minor: 2 })
  assert.equal(send(state, client, request(major(state), VIDMODE.SwitchMode, [...u16(0), ...u16(1)])), null)
})

await test('an unknown minor opcode is BadRequest with the extension major', () => {
  const { state, client } = open()
  const bytes = send(state, client, request(major(state), 99)).bytes
  const view = view_of(bytes)
  assert.equal(bytes[0], 0, 'error packet')
  assert.equal(view.getUint8(1), ERROR.Request, 'BadRequest')
  assert.equal(view.getUint16(8, true), 99, 'minor opcode')
  assert.equal(view.getUint8(10), major(state), 'extension major')
})

await test('a nonzero screen is BadValue', () => {
  const { state, client } = open()
  const bytes = send(state, client, request(major(state), VIDMODE.GetPermissions, [...u16(1), ...u16(0)])).bytes
  assert.equal(view_of(bytes).getUint8(1), ERROR.Value, 'only screen 0 exists')
})

await test('QueryExtension advertises the XFree86-VidModeExtension name', () => {
  const { state, client } = open()
  const bytes = send(state, client, request(CORE.QueryExtension, 0, [
    ...u16(24), ...u16(0), ...[...new TextEncoder().encode('XFree86-VidModeExtension')],
  ])).bytes
  assert.equal(bytes[8], 1, 'present')
  assert.equal(bytes[9], major(state), 'major opcode')
})
