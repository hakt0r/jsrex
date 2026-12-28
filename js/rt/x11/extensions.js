// extensions — DAMAGE, XTEST and XInput2 request builders and reply parsers
// for the client surface. Minor opcodes and wire layouts mirror the server
// extension handlers in `rt:x11/server/ext`.

import { concat, i16, i32, pad4, request, u8, u16, u32, u16_at, u32_at } from './codec.js'
import { DAMAGE, DAMAGE_REPORT_LEVEL } from './server/protocol/damage.js'
import { XTEST, XTEST_FAKE_INPUT } from './server/protocol/xtest.js'
import {
  XINPUT,
  XINPUT_HIERARCHY,
  XINPUT_HIERARCHY_FLAG,
  XINPUT_DEVICE,
} from './server/protocol/xinput.js'

export { DAMAGE, DAMAGE_REPORT_LEVEL, XTEST, XTEST_FAKE_INPUT, XINPUT, XINPUT_HIERARCHY, XINPUT_HIERARCHY_FLAG, XINPUT_DEVICE }

const fp1616 = (value) => i32(Math.round(Number(value ?? 0) * 65536))
const fixed1616 = (value) => Math.round(Number(value ?? 0) * 65536)
const encoder = new TextEncoder()

export const damage_query_version = (major, client_major = 1, client_minor = 1) =>
  request(major, DAMAGE.QueryVersion, concat([u32(client_major), u32(client_minor)]))

export const damage_create = (major, { damage, drawable, level = 0 }) =>
  request(major, DAMAGE.Create, concat([u32(damage), u32(drawable), u8(level), new Uint8Array(3)]))

export const damage_select = damage_create

export const damage_destroy = (major, damage) => request(major, DAMAGE.Destroy, u32(damage))

export const damage_subtract = (major, { damage, repair = 0, parts = 0 }) =>
  request(major, DAMAGE.Subtract, concat([u32(damage), u32(repair), u32(parts)]))

export const damage_add = (major, { damage, repair = 0, parts = 0 }) =>
  request(major, DAMAGE.Add, concat([u32(damage), u32(repair), u32(parts)]))

export const xtest_query_version = (major, client_major = 2, client_minor = 2) =>
  request(major, XTEST.GetVersion, concat([u8(client_major), u8(0), u16(client_minor)]))

export const xtest_fake_input = (major, {
  type, detail = 0, time = 0, root = 0, x = 0, y = 0, deviceid = 0,
}) =>
  request(major, XTEST.FakeInput, concat([
    u8(type), u8(detail), u16(0),
    u32(time), u32(root), u32(0), u32(0),
    i16(x), i16(y), u32(0), u16(0), u8(0), u8(deviceid),
  ]))

export const xtest_grab_control = (major, impervious = false) =>
  request(major, XTEST.GrabControl, concat([u8(impervious ? 1 : 0), new Uint8Array(3)]))

export const xi_query_version = (major, client_major = 2, client_minor = 4) =>
  request(major, XINPUT.XIQueryVersion, concat([u16(client_major), u16(client_minor)]))

export const xi_select_events = (major, { window, events = [] }) =>
  request(major, XINPUT.XISelectEvents, concat([
    u32(window), u16(events.length), u16(0),
    ...events.map((entry) => {
      const words = Array.isArray(entry.mask) ? entry.mask : [entry.mask]
      return concat([u16(entry.deviceid ?? 0), u16(words.length), ...words.map(u32)])
    }),
  ]))

export const xi_add_master = (name, { send_core = false, enabled = true } = {}) => {
  const bytes = encoder.encode(name)
  const padding = pad4(bytes.length)
  const total = 8 + bytes.length + padding
  return concat([
    u16(XINPUT_HIERARCHY.AddMaster), u16(total / 4), u16(bytes.length),
    u8(send_core ? 1 : 0), u8(enabled ? 1 : 0),
    bytes, new Uint8Array(padding),
  ])
}

export const xi_remove_master = (id, {
  return_mode = XINPUT_HIERARCHY.Floating, pointer = 0, keyboard = 0,
} = {}) =>
  concat([
    u16(XINPUT_HIERARCHY.RemoveMaster), u16(3), u16(id),
    u8(return_mode), u8(0), u16(pointer), u16(keyboard),
  ])

export const xi_attach_slave = (id, master) =>
  concat([u16(XINPUT_HIERARCHY.AttachSlave), u16(2), u16(id), u16(master)])

export const xi_detach_slave = (id) =>
  concat([u16(XINPUT_HIERARCHY.DetachSlave), u16(2), u16(id), u16(0)])

export const xi_change_hierarchy = (major, changes = []) =>
  request(major, XINPUT.XIChangeHierarchy, concat([u16(changes.length), u16(0), ...changes]))

export const xi_warp_pointer = (major, {
  src = 0, dst = 0, src_x = 0, src_y = 0, src_width = 0, src_height = 0,
  dst_x = 0, dst_y = 0, deviceid,
}) =>
  request(major, XINPUT.XIWarpPointer, concat([
    u32(src), u32(dst),
    fp1616(src_x), fp1616(src_y), u16(src_width), u16(src_height),
    fp1616(dst_x), fp1616(dst_y), u16(deviceid), u16(0),
  ]))

export const xi_query_pointer = (major, { window, deviceid = 0 }) =>
  request(major, XINPUT.XIQueryPointer, concat([u32(window), u16(deviceid), u16(0)]))

export const xi_grab_device = (major, {
  window, time = 0, cursor = 0, deviceid, grab_mode = 1, paired_mode = 1,
  owner_events = false, mask = [],
}) =>
  request(major, XINPUT.XIGrabDevice, concat([
    u32(window), u32(time), u32(cursor), u16(deviceid),
    u8(grab_mode), u8(paired_mode), u8(owner_events ? 1 : 0), u8(0),
    u16(mask.length), ...mask.map(u32),
  ]))

export const xi_grab_pointer = (major, { window, deviceid = 2, mask = [], ...options } = {}) =>
  xi_grab_device(major, { ...options, window, deviceid, mask })

export const xi_grab_keyboard = (major, { window, deviceid = 3, mask = [], ...options } = {}) =>
  xi_grab_device(major, { ...options, window, deviceid, mask })

export const xi_ungrab_device = (major, { time = 0, deviceid }) =>
  request(major, XINPUT.XIUngrabDevice, concat([u32(time), u16(deviceid), u16(0)]))

export const xi_allow_events = (major, { time = 0, deviceid, mode = 0 }) =>
  request(major, XINPUT.XIAllowEvents, concat([u32(time), u16(deviceid), u8(mode), u8(0)]))

export const xi_set_focus = (major, { window, time = 0, deviceid = 0 }) =>
  request(major, XINPUT.XISetFocus, concat([u32(window), u32(time), u16(deviceid), u16(0)]))

export const xi_get_focus = (major, deviceid = 0) =>
  request(major, XINPUT.XIGetFocus, concat([u16(deviceid), u16(0)]))

export const xi_query_device = (major, deviceid = 0) =>
  request(major, XINPUT.XIQueryDevice, concat([u16(deviceid), u16(0)]))

export const parse_xi_query_pointer = (reply) => ({
  root: u32_at(reply, 8),
  child: u32_at(reply, 12),
  root_x: fixed1616(u32_at(reply, 16)) / 65536,
  root_y: fixed1616(u32_at(reply, 20)) / 65536,
  win_x: fixed1616(u32_at(reply, 24)) / 65536,
  win_y: fixed1616(u32_at(reply, 28)) / 65536,
  same_screen: reply[32] === 1,
  buttons: u32_at(reply, 56),
})

export const parse_xi_grab_reply = (reply) => reply[8]

export const parse_xi_devices = (reply) => {
  const count = u16_at(reply, 8)
  const devices = []
  let offset = 32
  const decoder = new TextDecoder()
  for (let index = 0; index < count; index++) {
    if (offset + 12 > reply.length) break
    const id = u16_at(reply, offset)
    const use = u16_at(reply, offset + 2)
    const attachment = u16_at(reply, offset + 4)
    const class_count = u16_at(reply, offset + 6)
    const name_length = u16_at(reply, offset + 8)
    const enabled = reply[offset + 10] !== 0
    const name_start = offset + 12
    const name = decoder.decode(reply.subarray(name_start, name_start + name_length))
    offset = (name_start + name_length + 3) & ~3
    let classes = 0
    for (let cls = 0; cls < class_count && offset + 4 <= reply.length; cls++) {
      const length = u16_at(reply, offset + 2)
      const bytes = Math.max(4, length * 4)
      offset += bytes
      classes += 1
    }
    devices.push({ id, use, attachment, name, enabled, classes })
  }
  return { count, devices }
}
