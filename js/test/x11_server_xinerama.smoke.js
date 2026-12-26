// Xinerama — one screen per active RandR output, falling back to the root when
// nothing is active.

import { test, assert } from 'test:runner'
import { XINERAMA } from 'rt:x11/server/protocol/xinerama.js'
import { open_ext_client as open_client, request, send, u32 } from './x11_server_harness.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const mode = (width, height) => ({
  name: `${width}x${height}`, clock: width * height * 60, hdisplay: width, vdisplay: height,
  hsyncStart: width + 8, hsyncEnd: width + 16, htotal: width + 160, hskew: 0,
  vsyncStart: height + 1, vsyncEnd: height + 4, vtotal: height + 40, vrefresh: 60,
})

const OUTPUTS = [
  {
    name: 'eDP-1', id: 0x101, crtc: 0x11, x: 0, y: 0, width: 1920, height: 1080,
    connected: true, active: true, primary: true, mode: mode(1920, 1080),
  },
  {
    name: 'DP-1', id: 0x102, crtc: 0x12, x: 1920, y: 0, width: 1680, height: 1080,
    connected: true, active: true, primary: false, mode: mode(1680, 1080),
  },
  {
    name: 'HDMI-A-1', id: 0x103, crtc: 0x13, x: 0, y: 0, width: 0, height: 0,
    connected: true, active: false, primary: false, mode: null,
  },
]

const major = (state) => state.byName.get('Xinerama').major

const screens = (state, client) => {
  const bytes = send(state, client, request(major(state), XINERAMA.QueryScreens)).bytes
  const view = view_of(bytes)
  const count = view.getUint32(8, true)
  return {
    bytes,
    count,
    list: Array.from({ length: count }, (_, index) => {
      const at = 32 + index * 8
      return {
        x: view.getInt16(at, true),
        y: view.getInt16(at + 2, true),
        width: view.getUint16(at + 4, true),
        height: view.getUint16(at + 6, true),
      }
    }),
  }
}

await test('QueryScreens reports one Xinerama screen per active output', () => {
  const { state, client } = open_client()
  state.hooks.ext.randr = { outputs: () => OUTPUTS }
  const result = screens(state, client)
  assert.equal(result.bytes[0], 1)
  assert.equal(result.count, 2, 'only the two active outputs')
  assert.equal(view_of(result.bytes).getUint32(4, true), 4, 'two eight-byte screen records')
  assert.equal(result.bytes.length, 48)
  assert.deepEqual(result.list, [
    { x: 0, y: 0, width: 1920, height: 1080 },
    { x: 1920, y: 0, width: 1680, height: 1080 },
  ])
  const count = send(state, client, request(major(state), XINERAMA.GetScreenCount, u32(0x51))).bytes
  assert.equal(count[0], 1)
  assert.equal(count[1], 2, 'screen count')
  assert.equal(view_of(count).getUint32(8, true), 0x51, 'request window echoed')
  const size = send(state, client, request(major(state), XINERAMA.GetScreenSize)).bytes
  assert.equal(view_of(size).getUint32(8, true), state.screen.width)
  assert.equal(view_of(size).getUint32(12, true), state.screen.height)
})

await test('QueryScreens keeps the single root-covering screen without active outputs', () => {
  const { state, client } = open_client()
  state.hooks.ext.randr = { outputs: () => [] }
  const result = screens(state, client)
  assert.equal(result.count, 1)
  assert.deepEqual(result.list, [{
    x: 0, y: 0, width: state.screen.width, height: state.screen.height,
  }])
  const count = send(state, client, request(major(state), XINERAMA.GetScreenCount, u32(0x52))).bytes
  assert.equal(count[1], 1)
  const active = send(state, client, request(major(state), XINERAMA.IsActive)).bytes
  assert.equal(view_of(active).getUint32(8, true), 1)
})

await test('a single active output is one screen with its own geometry', () => {
  const { state, client } = open_client()
  state.hooks.ext.randr = { outputs: () => [OUTPUTS[0]] }
  const result = screens(state, client)
  assert.equal(result.count, 1)
  assert.deepEqual(result.list, [{ x: 0, y: 0, width: 1920, height: 1080 }])
})
