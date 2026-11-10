// XInputExtension 2.4 — XI1/XI2 devices, selections and the XI2 event path.

import {
  XINPUT,
  XINPUT_EVENT,
  XINPUT_CLASS,
  XINPUT_ERROR,
  XINPUT_HIERARCHY,
  XI2_EVENT_MASK,
} from 'rt:x11/server/protocol/xinput.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { apply_focus } from 'rt:x11/server/core/input.js'
import { grab_keyboard, grab_pointer, ungrab_keyboard, ungrab_pointer } from 'rt:x11/server/grabs.js'
import { KEYCODE_MAX, KEYCODE_MIN, TABLE } from 'rt:x11/server/keymap.js'
import { fp1616, fp3232, write_mods } from './xinput-wire.js'
import { deliver_xi2 } from './xinput-events.js'
import {
  LEGACY, change_property, delete_property, get_property, get_selected_events,
  legacy_change_property, legacy_delete_property, legacy_get_property,
  legacy_list_properties, list_properties, select_events,
} from './xinput-properties.js'

const BAD_DEVICE = XINPUT_ERROR.BadDevice
const bad_device = (ctx, id) => ctx.error(ctx.extension.firstError + BAD_DEVICE, id)
const SERVER_MAJOR = 2
const SERVER_MINOR = 4
const ALL_DEVICES = 0
const BUTTONS = 5
const NEUTRAL_MODS = Object.freeze({ base: 0, latched: 0, locked: 0, effective: 0, group: 0, lockedGroup: 0 })
const NO_INPUT = Object.freeze({
  device_by_id: () => null,
  pointer_window: () => null,
  sync_pointer_cursor: () => null,
  warp: () => null,
  keyboard_mods: () => NEUTRAL_MODS,
})

const input_of = (state) => state.hooks.ext?.input ?? NO_INPUT
const device_by_id = (state, id) => input_of(state).device_by_id(state, id)
const pointer_window = (state) => input_of(state).pointer_window(state)
const sync_pointer_cursor = (state) => input_of(state).sync_pointer_cursor(state)
const warp = (state, x, y) => input_of(state).warp(state, x, y)
const keyboard_mods = (state) => input_of(state).keyboard_mods(state)

export const extension = {
  name: 'XInputExtension',
  handle(ctx) {
    ctx.state.xiDeliver = (event) => deliver_xi2(ctx.state, event)
    const r = ctx.req.r
    switch (ctx.req.data) {
      case XINPUT.GetExtensionVersion: return extension_version(ctx)
      case XINPUT.ListInputDevices: return list_devices(ctx)
      case XINPUT.OpenDevice: return device_request(ctx, r, true)
      case XINPUT.CloseDevice: return device_request(ctx, r, false)
      case XINPUT.XIQueryPointer: return query_pointer(ctx, r)
      case XINPUT.XIWarpPointer: return warp_pointer(ctx, r)
      case XINPUT.XIChangeCursor: return change_cursor(ctx, r)
      case XINPUT.XIChangeHierarchy: return change_hierarchy(ctx, r)
      case XINPUT.XISetClientPointer: return set_client_pointer(ctx, r)
      case XINPUT.XIGetClientPointer: return get_client_pointer(ctx, r)
      case XINPUT.XISelectEvents: return select_events(ctx, r)
      case XINPUT.XIQueryVersion: return query_version(ctx, r)
      case XINPUT.XIQueryDevice: return query_device(ctx, r)
      case XINPUT.XISetFocus: return set_focus_device(ctx, r)
      case XINPUT.XIGetFocus: return get_focus(ctx, r)
      case XINPUT.XIGrabDevice: return grab_device(ctx, r)
      case XINPUT.XIUngrabDevice: return ungrab_device(ctx, r)
      case XINPUT.XIAllowEvents: return allow_events(ctx, r)
      case XINPUT.XIPassiveGrabDevice: return passive_grab(ctx, r)
      case XINPUT.XIPassiveUngrabDevice: return passive_ungrab(ctx, r)
      case XINPUT.XIListProperties: return list_properties(ctx, r)
      case XINPUT.XIChangeProperty: return change_property(ctx, r)
      case XINPUT.XIDeleteProperty: return delete_property(ctx, r)
      case XINPUT.XIGetProperty: return get_property(ctx, r)
      case XINPUT.XIGetSelectedEvents: return get_selected_events(ctx, r)
      case LEGACY.ListDeviceProperties: return legacy_list_properties(ctx, r)
      case LEGACY.ChangeDeviceProperty: return legacy_change_property(ctx, r)
      case LEGACY.DeleteDeviceProperty: return legacy_delete_property(ctx, r)
      case LEGACY.GetDeviceProperty: return legacy_get_property(ctx, r)
      default: return ctx.bad()
    }
  },
}

const extension_version = (ctx) =>
  ctx.reply(XINPUT.GetExtensionVersion, (w) => w.u16(SERVER_MAJOR).u16(SERVER_MINOR).u8(1).pad(3))

const query_version = (ctx, r) => {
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
const list_devices = (ctx) => {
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
const device_request = (ctx, r, reply) => {
  const id = r.u8()
  r.pad(1)
  if (device_by_id(ctx.state, id) === null) return bad_device(ctx, id)
  return reply ? ctx.reply(XINPUT.OpenDevice) : null
}
const use_of = (device) => {
  if (device.use === 'master') return device.type === 'keyboard' ? 2 : 1
  return device.type === 'keyboard' ? 4 : 3
}
const paired_master = (state, device) =>
  state.input.devices.find((other) => other.use === 'master' && other.type !== device.type)
const attachment_of = (state, device) =>
  device.use === 'master' ? paired_master(state, device)?.id ?? 0 : device.attachment ?? 0
const write_key_class = (w) => {
  const codes = [...TABLE.keys()].sort((left, right) => left - right)
  w.u16(XINPUT_CLASS.Key).u16(2 + codes.length).u16(0).u16(codes.length)
  for (const code of codes) w.u32(code)
}
const write_button_class = (w, device) => {
  const count = device.buttons ?? BUTTONS
  const words = Math.ceil(count / 32)
  w.u16(XINPUT_CLASS.Button).u16(2 + words + count).u16(0).u16(count)
  for (let i = 0; i < words; i++) w.u32(0)
  for (let i = 0; i < count; i++) w.u32(0)
}
const write_valuator_class = (w, state, device, number) => {
  const vertical = number === 1
  const maximum = vertical ? state.screen.height : state.screen.width
  const value = vertical ? state.input.pointer.y : state.input.pointer.x
  w.u16(XINPUT_CLASS.Valuator).u16(11).u16(0).u16(number)
  w.u32(0)
  fp3232(w, 0)
  fp3232(w, maximum)
  fp3232(w, value)
  w.u32(1).u8(1).u8(0).u16(0)
}
const write_device = (w, state, device) => {
  const name = device.name ?? ''
  const classes = device.type === 'keyboard' ? 1 : 3
  w.u16(device.id).u16(use_of(device)).u16(attachment_of(state, device))
  w.u16(classes).u16(name.length).u8(device.enabled === false ? 0 : 1).u8(0)
  w.string8(name)
  w.align()
  if (device.type === 'keyboard') return write_key_class(w)
  write_button_class(w, device)
  write_valuator_class(w, state, device, 0)
  write_valuator_class(w, state, device, 1)
}
const ALL_MASTER = 1
const masters = (device) => device.use === 'master'
const selected_devices = (state, requested) => {
  if (requested === ALL_DEVICES) return state.input.devices
  if (requested === ALL_MASTER) return state.input.devices.filter(masters)
  return state.input.devices.filter((device) => device.id === requested)
}
const query_device = (ctx, r) => {
  const requested = r.u16()
  r.pad(2)
  const devices = selected_devices(ctx.state, requested)
  return ctx.reply(XINPUT.XIQueryDevice, (w) => {
    w.u16(devices.length).pad(22)
    for (const device of devices) write_device(w, ctx.state, device)
  })
}
const query_pointer = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  r.u16()
  r.u16()
  const state = ctx.state
  const pointer = state.input.pointer
  const winX = pointer.x - (window?.x ?? 0)
  const winY = pointer.y - (window?.y ?? 0)
  const mods = keyboard_mods(state)
  return ctx.reply(XINPUT.XIQueryPointer, (w) => {
    w.u32(state.screen.root).u32(0)
    fp1616(w, pointer.x)
    fp1616(w, pointer.y)
    fp1616(w, winX)
    fp1616(w, winY)
    w.u8(1).u8(0).u16(1)
    write_mods(w, mods)
    w.u32(pointer.buttons)
  })
}
const warp_pointer = (ctx, r) => {
  r.skip(20)
  const dstX = Math.round(r.i32() / 65536)
  const dstY = Math.round(r.i32() / 65536)
  const deviceid = r.u16()
  r.pad(2)
  if (device_by_id(ctx.state, deviceid) === null) return ctx.error(BAD_DEVICE, deviceid)
  warp(ctx.state, dstX, dstY)
  return null
}
const change_cursor = (ctx, r) => {
  const window = r.u32()
  const cursor = r.u32()
  const deviceid = r.u16()
  r.pad(2)
  ctx.state.xiCursor = { window, cursor, deviceid }
  return null
}
const change_hierarchy = (ctx, r) => {
  const count = r.u16()
  r.pad(2)
  let error = null
  for (let i = 0; i < count && error === null; i++) {
    const start = r.position
    const type = r.u16()
    const length = r.u16()
    const end = start + length * 4
    if (length < 1 || end > r.length) return ctx.error(ERROR.Value, type)
    if (type === XINPUT_HIERARCHY.AddMaster) error = add_master_change(ctx, r)
    else if (type === XINPUT_HIERARCHY.RemoveMaster) error = remove_master_change(ctx, r)
    else if (type === XINPUT_HIERARCHY.AttachSlave) error = attach_slave_change(ctx, r)
    else if (type === XINPUT_HIERARCHY.DetachSlave) error = detach_slave_change(ctx, r)
    else error = ctx.error(ERROR.Value, type)
    r.position = end
  }
  return error
}

const CORE_MASTER = Object.freeze({ pointer: 2, keyboard: 3 })

const next_device_id = (state) => {
  let id = 6
  while (device_by_id(state, id) !== null) id += 1
  return id
}

const create_master = (state, name, type, enabled) => {
  const id = next_device_id(state)
  const device = { id, name, use: 'master', type, attachment: 0, enabled }
  if (type === 'pointer') Object.assign(device, { buttons: BUTTONS, axes: 2, scroll: true })
  state.input.devices.push(device)
}

const add_master_change = (ctx, r) => {
  const nameLength = r.u16()
  r.u8()
  const enabled = r.u8() !== 0
  if (nameLength === 0) return ctx.error(ERROR.Value, XINPUT_HIERARCHY.AddMaster)
  const name = r.string8(nameLength)
  create_master(ctx.state, name, 'pointer', enabled)
  create_master(ctx.state, name, 'keyboard', enabled)
  return null
}

const detach_slaves = (state, masterId, returnMode, target) => {
  for (const device of state.input.devices) {
    if (device.use !== 'slave' || device.attachment !== masterId) continue
    const destination = returnMode === XINPUT_HIERARCHY.AttachToMaster ? device_by_id(state, target) : null
    device.attachment = destination !== null && destination.use === 'master' && destination.type === device.type
      ? target
      : 0
  }
}

const remove_master_change = (ctx, r) => {
  const id = r.u16()
  const returnMode = r.u16()
  const target = r.u16()
  const device = device_by_id(ctx.state, id)
  if (device === null || device.use !== 'master') return bad_device(ctx, id)
  if (id === CORE_MASTER[device.type]) return bad_device(ctx, id)
  if (returnMode !== XINPUT_HIERARCHY.AttachToMaster && returnMode !== XINPUT_HIERARCHY.Floating) {
    return ctx.error(ERROR.Value, returnMode)
  }
  detach_slaves(ctx.state, id, returnMode, target)
  ctx.state.input.devices = ctx.state.input.devices.filter((other) => other !== device)
  return null
}

const attach_slave_change = (ctx, r) => {
  const id = r.u16()
  const masterId = r.u16()
  const slave = device_by_id(ctx.state, id)
  const master = device_by_id(ctx.state, masterId)
  if (slave === null || slave.use !== 'slave') return bad_device(ctx, id)
  if (master === null || master.use !== 'master') return bad_device(ctx, masterId)
  if (slave.type !== master.type) return ctx.error(ERROR.Match, id)
  slave.attachment = masterId
  return null
}

const detach_slave_change = (ctx, r) => {
  const id = r.u16()
  r.pad(2)
  const slave = device_by_id(ctx.state, id)
  if (slave === null || slave.use !== 'slave') return bad_device(ctx, id)
  slave.attachment = 0
  return null
}
const set_client_pointer = (ctx, r) => {
  r.u32()
  const deviceid = r.u16()
  r.pad(2)
  const table = ctx.state.clientPointer ?? (ctx.state.clientPointer = new Map())
  table.set(ctx.client.id, deviceid)
  return null
}
const get_client_pointer = (ctx, r) => { r.u32(); const table = ctx.state.clientPointer ?? new Map(); return ctx.reply(XINPUT.XIGetClientPointer, (w) => w.u32(table.get(ctx.client.id) ?? 2)) }
const XI_REVERT_TO_PARENT = 2
const set_focus_device = (ctx, r) => {
  const focus = r.u32()
  r.skip(8)
  if (focus !== 0 && focus !== 1 && ctx.res(focus, 'window') === null) return ctx.error(ERROR.Window, focus)
  return apply_focus(ctx.state, focus, XI_REVERT_TO_PARENT)
}
const get_focus = (ctx, r) => { r.skip(4); return ctx.reply(XINPUT.XIGetFocus, (w) => w.u32(ctx.state.input.keyboard.focus)) }
const grab_device = (ctx, r) => {
  const window = r.u32()
  const time = r.u32()
  const cursor = r.u32()
  const deviceid = r.u16()
  const grabMode = r.u8()
  const pairedMode = r.u8()
  const ownerEvents = r.u8()
  r.pad(1)
  const maskLen = r.u16()
  for (let i = 0; i < maskLen; i++) r.u32()
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  const status = device.type === 'keyboard'
    ? grab_keyboard(ctx.state, { client: ctx.client, window, ownerEvents, pointerMode: grabMode, keyboardMode: pairedMode, time })
    : grab_pointer(ctx.state, {
      client: ctx.client, window, ownerEvents, eventMask: 0, pointerMode: grabMode, keyboardMode: pairedMode,
      confineTo: 0, cursor, time,
    })
  if (device.type !== 'keyboard') sync_pointer_cursor(ctx.state)
  return ctx.reply(XINPUT.XIGrabDevice, (w) => w.u8(status).pad(23))
}
const ungrab_device = (ctx, r) => {
  const time = r.u32()
  const deviceid = r.u16()
  r.pad(2)
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  if (device.type === 'keyboard') ungrab_keyboard(ctx.state, { client: ctx.client, time })
  else {
    ungrab_pointer(ctx.state, { client: ctx.client, time })
    sync_pointer_cursor(ctx.state)
  }
  return null
}
const allow_events = (ctx, r) => { r.skip(12); return null }
const passive_grab = (ctx, r) => {
  const deviceid = r.u16()
  r.pad(2)
  r.skip(12)
  const detail = r.i32()
  const numModifiers = r.u16(); const maskLen = r.u16()
  const grabMode = r.u8(); const pairedMode = r.u8(); const ownerEvents = r.u8()
  r.pad(1)
  for (let i = 0; i < maskLen; i++) r.u32()
  const modifiers = []
  for (let i = 0; i < numModifiers; i++) modifiers.push(r.u32())
  ctx.state.xiPassiveGrab = { deviceid, detail, modifiers, grabMode, pairedMode, ownerEvents }
  return ctx.reply(XINPUT.XIPassiveGrabDevice, (w) => {
    w.u16(numModifiers).pad(22)
    for (const modifier of modifiers) w.u32(modifier)
  })
}
const passive_ungrab = (ctx, r) => { r.skip(4); r.skip(8); r.i32(); const n = r.u16(); r.pad(2); for (let i = 0; i < n; i++) r.u32(); ctx.state.xiPassiveGrab = null; return null }
