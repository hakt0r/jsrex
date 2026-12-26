// RandR outputs — every mode, the active CRTC mode, and SetCrtcConfig wired to
// the backend hook. Reply lengths are checked because libxcb aborts on a short
// or over-long reply.

import { test, assert } from 'test:runner'
import { RANDR, RANDR_ERROR, RANDR_EVENT, RANDR_NOTIFY_MASK, RANDR_ROTATION } from 'rt:x11/server/protocol/randr.js'
import { open_ext_client as open_client, request, send, u16, u32, i16 } from './x11_server_harness.js'

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

const mode = (name, width, height, vrefresh = 60, flags = 0) => ({
  name, clock: width * height * vrefresh, hdisplay: width, vdisplay: height,
  hsyncStart: width + 8, hsyncEnd: width + 16, htotal: width + 160, hskew: 0,
  vsyncStart: height + 1, vsyncEnd: height + 4, vtotal: height + 40, vrefresh, flags, type: 0,
})

const LAPTOP_MODES = [mode('1920x1080', 1920, 1080, 60, 8), mode('1280x720', 1280, 720, 60)]
const DOCK_MODES = [mode('2560x1440', 2560, 1440, 75)]

const OUTPUTS = [
  {
    name: 'eDP-1', id: 0x101, crtc: 0x11, width: 1920, height: 1080, x: 0, y: 0,
    mmWidth: 300, mmHeight: 190, connected: true, primary: true, active: true,
    mode: LAPTOP_MODES[0], modes: LAPTOP_MODES,
  },
  {
    name: 'DP-1', id: 0x102, crtc: 0x12, width: 2560, height: 1440, x: 0, y: 0,
    mmWidth: 500, mmHeight: 300, connected: true, primary: false, active: false,
    mode: null, modes: DOCK_MODES,
  },
  {
    name: 'HDMI-A-1', id: 0x201, crtc: 0x21, width: 0, height: 0, x: 0, y: 0,
    mmWidth: 0, mmHeight: 0, connected: false, primary: false, active: false,
    mode: null, modes: [],
  },
]

const with_outputs = (configure = null, rescan = null) => {
  const { state, client } = open_client()
  let records = OUTPUTS.map((output) => ({ ...output }))
  state.hooks.ext.randr = {
    outputs: () => records,
    ...(configure === null ? {} : { configure }),
    ...(rescan === null ? {} : { rescan: (target) => rescan(target, (next) => { records = next }) }),
  }
  return { state, client, replace: (next) => { records = next } }
}

const major = (state) => state.byName.get('RANDR').major

const screen_resources = (state, client) => {
  const bytes = send(state, client, request(major(state), RANDR.GetScreenResources, [...u32(state.screen.root)])).bytes
  const view = view_of(bytes)
  const crtcs = view.getUint16(16, true)
  const outputs = view.getUint16(18, true)
  const modes = view.getUint16(20, true)
  const nameLength = view.getUint16(22, true)
  const names = []
  const modeBase = 32 + (crtcs + outputs) * 4
  const namesBase = modeBase + modes * 32
  let nameAt = namesBase
  const ids = []
  for (let index = 0; index < outputs; index++) ids.push(view.getUint32(32 + (crtcs + index) * 4, true))
  const decoder = new TextDecoder()
  for (let index = 0; index < modes; index++) {
    const length = view.getUint16(modeBase + index * 32 + 26, true)
    names.push(decoder.decode(bytes.subarray(nameAt, nameAt + length)))
    nameAt += length
  }
  return { bytes, view, crtcs, outputs, modes, ids, names, nameLength, namesBase, namesEnd: nameAt }
}

const output_info = (state, client, id) => {
  const bytes = send(state, client, request(major(state), RANDR.GetOutputInfo, [...u32(id), ...u32(0)])).bytes
  const view = view_of(bytes)
  const crtcs = view.getUint16(26, true)
  const modes = view.getUint16(28, true)
  const nameLength = view.getUint16(34, true)
  const modeIds = Array.from({ length: modes }, (_, index) => view.getUint32(36 + crtcs * 4 + index * 4, true))
  return { bytes, view, crtcs, modes, nameLength, modeIds }
}

const crtc_info = (state, client, id) => {
  const bytes = send(state, client, request(major(state), RANDR.GetCrtcInfo, [...u32(id), ...u32(0)])).bytes
  const view = view_of(bytes)
  return {
    bytes,
    view,
    status: bytes[1],
    width: view.getUint16(16, true),
    height: view.getUint16(18, true),
    mode: view.getUint32(20, true),
  }
}

const set_crtc = (state, client, { crtc, mode: modeId = 0, outputs = [], x = 0, y = 0 }) => {
  const body = [
    ...u32(crtc), ...u32(state.time), ...u32(state.time), ...i16(x), ...i16(y),
    ...u32(modeId), ...u16(1), ...u16(0), ...outputs.flatMap((id) => u32(id)),
  ]
  return send(state, client, request(major(state), RANDR.SetCrtcConfig, body)).bytes
}

const packets = (bytes) => {
  const out = []
  for (let at = 0; at + 32 <= bytes.length; at += 32) out.push(bytes.subarray(at, at + 32))
  return out
}

const event_types = (bytes) => packets(bytes).filter((packet) => packet[0] !== 1).map((packet) => packet[0])

await test('GetScreenResources advertises every output and every mode', () => {
  const { state, client } = with_outputs()
  const result = screen_resources(state, client)
  assert.equal(result.bytes[0], 1, 'a reply')
  assert.equal(result.view.getUint32(4, true), (result.bytes.length - 32) / 4, 'the length field matches the body')
  assert.equal(result.outputs, 3, 'all three connectors')
  assert.deepEqual(result.ids, [0x101, 0x102, 0x201], 'output ids in order')
  assert.equal(result.modes, 3, 'two laptop modes plus one dock mode')
  assert.equal(result.nameLength, result.namesEnd - result.namesBase, 'mode names are packed without per-name padding')
  assert.equal(result.bytes.length, (result.namesEnd + 3) & ~3, 'only the reply tail is padded to a word boundary')
  assert.deepEqual(result.names, ['1920x1080', '1280x720', '2560x1440'], 'every connector mode is named')
})

await test('GetOutputInfo lists all modes of a connected output', () => {
  const { state, client } = with_outputs()
  const resources = screen_resources(state, client)
  const info = output_info(state, client, 0x101)
  assert.equal(info.bytes[0], 1, 'a reply')
  assert.equal(info.view.getUint32(4, true), (info.bytes.length - 32) / 4, 'reply length matches')
  assert.equal(info.view.getUint8(24), 0, 'connected')
  assert.equal(info.crtcs, 1, 'one crtc')
  assert.equal(info.modes, 2, 'both modes of the connector')
  const modeBase = 32 + (resources.crtcs + resources.outputs) * 4
  assert.equal(info.modeIds[0], resources.view.getUint32(modeBase, true), 'the first mode id')
  assert.equal(info.modeIds[1], resources.view.getUint32(modeBase + 32, true), 'the second mode id')
  assert.equal(new Set(info.modeIds).size, 2, 'mode ids are distinct')
})

await test('a disconnected output has no crtc and no modes', () => {
  const { state, client } = with_outputs()
  const info = output_info(state, client, 0x201)
  assert.equal(info.view.getUint8(24), 1, 'disconnected')
  assert.equal(info.crtcs, 0)
  assert.equal(info.modes, 0)
})

await test('GetCrtcInfo reports the active mode and geometry', () => {
  const { state, client } = with_outputs()
  const resources = screen_resources(state, client)
  const info = crtc_info(state, client, 0x11)
  assert.equal(info.status, 0, 'Success')
  assert.equal(info.width, 1920)
  assert.equal(info.height, 1080)
  const modeBase = 32 + (resources.crtcs + resources.outputs) * 4
  assert.equal(info.mode, resources.view.getUint32(modeBase, true), 'the first mode is active')
  const dock = crtc_info(state, client, 0x12)
  assert.equal(dock.mode, 0, 'a secondary output is not scanned out')
  assert.equal(dock.width, 0)
})

await test('SetCrtcConfig calls the backend and emits RRNotify plus ScreenChange', () => {
  const calls = []
  const configure = (target, change) => {
    calls.push(change)
    const output = target.hooks.ext.randr.outputs().find((candidate) => candidate.id === change.outputId)
    if (output !== undefined && change.off !== true) {
      output.active = true
      output.crtc = change.crtc
      output.x = change.x
      output.y = change.y
      output.mode = change.mode
      output.width = change.mode.hdisplay
      output.height = change.mode.vdisplay
    }
    return { ok: true, status: 0 }
  }
  const { state, client } = with_outputs(configure)
  const resources = screen_resources(state, client)
  const modeBase = 32 + (resources.crtcs + resources.outputs) * 4
  const modeId = resources.view.getUint32(modeBase + 32, true)
  const mask = RANDR_NOTIFY_MASK.ScreenChange | RANDR_NOTIFY_MASK.CrtcChange | RANDR_NOTIFY_MASK.OutputChange
  send(state, client, request(major(state), RANDR.SelectInput,
    [...u32(state.screen.root), ...u16(mask), ...u16(0)]))
  const bytes = set_crtc(state, client, { crtc: 0x12, mode: modeId, outputs: [0x102] })
  assert.equal(calls.length, 1, 'the backend is called once')
  assert.equal(calls[0].outputId, 0x102)
  assert.equal(calls[0].mode.id, modeId)
  assert.equal(calls[0].off, false)
  const reply = packets(bytes).find((packet) => packet[0] === 1)
  assert.equal(reply[1], 0, 'Success')
  const events = event_types(bytes)
  assert.ok(events.includes(89), 'ScreenChangeNotify')
  assert.ok(events.includes(90), 'RRNotify')
  const notify = packets(bytes).filter((packet) => packet[0] === 90)
  assert.ok(notify.some((packet) => packet[1] === 0), 'CrtcChange')
  assert.ok(notify.some((packet) => packet[1] === 1), 'OutputChange')
  const screen = packets(bytes).find((packet) => packet[0] === 89)
  const screen_view = view_of(screen)
  assert.equal(screen.length, 32, 'ScreenChangeNotify is one fixed 32-byte event')
  assert.equal(screen[1], RANDR_ROTATION.Rotate0, 'rotation stays Rotate0')
  assert.equal(screen_view.getUint16(24, true), state.screen.width, 'width follows sizeID and subpixelOrder')
  assert.equal(screen_view.getUint16(26, true), state.screen.height, 'height follows width')
  assert.equal(screen_view.getUint16(28, true), state.screen.mmWidth, 'millimetre width')
  assert.equal(screen_view.getUint16(30, true), state.screen.mmHeight, 'millimetre height')
})

await test('a failing backend returns the RandR failure status and no event', () => {
  const configure = () => ({ ok: false, status: 3 })
  const { state, client } = with_outputs(configure)
  send(state, client, request(major(state), RANDR.SelectInput,
    [...u32(state.screen.root), ...u16(RANDR_NOTIFY_MASK.ScreenChange), ...u16(0)]))
  const bytes = set_crtc(state, client, { crtc: 0x12, mode: 0x100, outputs: [0x102] })
  const reply = packets(bytes).find((packet) => packet[0] === 1)
  assert.equal(reply[1], 3, 'Failed')
  assert.deepEqual(event_types(bytes), [], 'a failed change emits nothing')
})

await test('an unknown mode is BadRRMode before the backend is called', () => {
  const calls = []
  const { state, client } = with_outputs((_state, change) => { calls.push(change); return { ok: true } })
  const bytes = set_crtc(state, client, { crtc: 0x12, mode: 0xdead, outputs: [0x102] })
  assert.equal(bytes[0], 0, 'an error')
  assert.equal(bytes[1], RANDR_ERROR.BadRRMode)
  assert.equal(calls.length, 0, 'no backend call')
})

await test('GetScreenResources answers from the published table without I/O', () => {
  let rescans = 0
  const rescan = () => { rescans += 1; return false }
  const { state, client } = with_outputs(null, rescan)
  const result = screen_resources(state, client)
  assert.equal(rescans, 0, 'a read request must never trigger a connector rescan')
  assert.equal(result.outputs, 3, 'the current table is the reply')
})

await test('SetScreenSize is a no-op that keeps the driven size', () => {
  const { state, client } = with_outputs()
  const before = { width: state.screen.width, height: state.screen.height }
  const body = [...u32(state.screen.root), ...u16(800), ...u16(600), ...u32(200), ...u32(150)]
  const output = send(state, client, request(major(state), RANDR.SetScreenSize, body))
  assert.equal(output, null, 'SetScreenSize has no reply')
  assert.deepEqual({ width: state.screen.width, height: state.screen.height }, before)
})

await test('SetOutputPrimary updates the primary output', () => {
  const { state, client } = with_outputs()
  send(state, client, request(major(state), RANDR.SetOutputPrimary, [...u32(state.screen.root), ...u32(0x102)]))
  const bytes = send(state, client, request(major(state), RANDR.GetOutputPrimary, [...u32(state.screen.root)])).bytes
  assert.equal(view_of(bytes).getUint32(8, true), 0x102)
})

await test('an unknown output is BadRROutput', () => {
  const { state, client } = with_outputs()
  const bytes = set_crtc(state, client, { crtc: 0x11, mode: 0, outputs: [0x999] })
  assert.equal(bytes[0], 0, 'an error')
  assert.equal(bytes[1], RANDR_ERROR.BadRROutput)
})

await test('RANDR event opcodes sit on the extension event base', () => {
  const { state } = with_outputs()
  assert.equal(state.byName.get('RANDR').firstEvent + RANDR_EVENT.ScreenChangeNotify, 89)
})
