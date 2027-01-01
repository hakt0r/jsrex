import { XINPUT } from 'rt:x11/server/protocol/xinput.js'
import { KEYCODE_MAX, KEYCODE_MIN, TABLE } from 'rt:x11/server/keymap.js'
import { BUTTONS, bad_device, device_by_id } from './xinput-target.js'

const SERVER_MAJOR = 2
const SERVER_MINOR = 4

export const extension_version = (ctx) =>
  ctx.reply(XINPUT.GetExtensionVersion, (w) => w.u16(SERVER_MAJOR).u16(SERVER_MINOR).u8(1).pad(3))

export const query_version = (ctx, r) => {
  r.u16()
  const client_minor = r.u16()
  return ctx.reply(XINPUT.XIQueryVersion, (w) => w.u16(SERVER_MAJOR).u16(Math.min(client_minor, SERVER_MINOR)))
}
const legacy_use_of = (device) => {
  if (device.use === 'master') return device.type === 'keyboard' ? 1 : 0
  return device.type === 'keyboard' ? 3 : 2
}
const legacy_type_of = (ctx, device) =>
  ctx.atom(device.type === 'keyboard' ? 'KEYBOARD' : device.type === 'tablet' ? 'TABLET' : 'MOUSE')
const legacy_class_count = (device) => (device.type === 'keyboard' ? 1 : 2)
const write_legacy_key = (w) => {
  const count = TABLE.size
  w.u8(0).u8(8).u8(KEYCODE_MIN).u8(KEYCODE_MAX).u16(count).pad(2)
}
const write_legacy_button = (w, device) => w.u8(1).u8(4).u16(device.buttons ?? BUTTONS)
const write_legacy_valuator = (w, state) => {
  w.u8(2).u8(32).u8(2).u8(0).u32(0)
  w.u32(1).i32(0).i32(state.screen.width)
  w.u32(1).i32(0).i32(state.screen.height)
}
const write_legacy_classes = (w, state, device) => {
  if (device.type === 'keyboard') return write_legacy_key(w)
  write_legacy_button(w, device)
  write_legacy_valuator(w, state)
}
const LIST_DEVICES_REPLY_TYPE = 2
export const list_devices = (ctx) => {
  const devices = ctx.state.input.devices
  return ctx.reply(LIST_DEVICES_REPLY_TYPE, (w) => {
    w.u8(devices.length).pad(23)
    for (const device of devices)
      w.u32(legacy_type_of(ctx, device)).u8(device.id).u8(legacy_class_count(device)).u8(legacy_use_of(device)).u8(0)
    for (const device of devices) write_legacy_classes(w, ctx.state, device)
    for (const device of devices) w.u8(device.name.length).string8(device.name)
    w.u8(0)
  })
}
export const device_request = (ctx, r, reply) => {
  const id = r.u8()
  r.pad(1)
  if (device_by_id(ctx.state, id) === null) return bad_device(ctx, id)
  return reply ? ctx.reply(XINPUT.OpenDevice) : null
}
