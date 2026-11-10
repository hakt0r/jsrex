// RandR providers — one modesetting provider so Present-aware clients enable
// XPresent, with the provider's real CRTC and output ids on the wire.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { RANDR, RANDR_ERROR } from 'rt:x11/server/protocol/randr.js'
import { open_ext_client as open_client, request, send, u32 } from './x11_server_harness.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const OUTPUTS = [
  {
    name: 'eDP-1', id: 508, crtc: 151, x: 0, y: 0, width: 16, height: 8,
    mmWidth: 300, mmHeight: 190, connected: true, primary: true,
    mode: { name: '16x8', clock: 1000, hdisplay: 16, htotal: 20, vdisplay: 8, vtotal: 10, vrefresh: 60 },
  },
  {
    name: 'DP-1', id: 509, crtc: 0, x: 0, y: 0, width: 0, height: 0,
    mmWidth: 0, mmHeight: 0, connected: false, primary: false, mode: null,
  },
]

const with_outputs = () => {
  const { state, client } = open_client()
  state.hooks.ext.randr = { outputs: () => OUTPUTS }
  return { state, client }
}

const major = (state) => state.byName.get('RANDR').major

await test('GetProviders reports the modesetting provider', () => {
  const { state, client } = with_outputs()
  const bytes = send(state, client, request(major(state), RANDR.GetProviders, [...u32(state.screen.root)])).bytes
  const view = view_of(bytes)
  assert.equal(bytes[0], 1, 'reply type')
  assert.equal(view.getUint16(12, true), 1, 'one provider')
  assert.equal(view.getUint32(32, true), 1, 'provider id 1')
  assert.equal(bytes.length, 36, 'a 32-byte header and one provider id')
})

await test('GetProviderInfo carries capabilities, crtcs, outputs and name', () => {
  const { state, client } = with_outputs()
  const bytes = send(state, client, request(major(state), RANDR.GetProviderInfo, [...u32(1), ...u32(0)])).bytes
  const view = view_of(bytes)
  assert.equal(bytes[0], 1, 'reply type')
  assert.equal(bytes[1], 0, 'status Success')
  assert.equal(view.getUint32(12, true), 0, 'capabilities are empty')
  assert.equal(view.getUint16(16, true), 1, 'one crtc')
  assert.equal(view.getUint16(18, true), 2, 'both outputs')
  assert.equal(view.getUint16(20, true), 0, 'no associated providers')
  const nameLength = view.getUint16(22, true)
  assert.equal(nameLength, 'modesetting'.length, 'name length')
  assert.equal(view.getUint32(32, true), 151, 'the real crtc id')
  assert.equal(view.getUint32(36, true), 508, 'the first output id')
  assert.equal(view.getUint32(40, true), 509, 'the second output id')
  const name = new TextDecoder().decode(bytes.subarray(44, 44 + nameLength))
  assert.equal(name, 'modesetting', 'the provider is named modesetting')
})

await test('an unknown provider is BadProvider', () => {
  const { state, client } = with_outputs()
  const bytes = send(state, client, request(major(state), RANDR.GetProviderInfo, [...u32(99), ...u32(0)])).bytes
  assert.equal(bytes[0], 0, 'an error packet')
  assert.equal(bytes[1], RANDR_ERROR.BadRRProvider, 'BadRRProvider')
  assert.equal(view_of(bytes).getUint32(4, true), 99, 'the offending provider')
})
