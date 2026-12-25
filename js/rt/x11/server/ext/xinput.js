// XInputExtension 2.4 — XI1/XI2 devices, selections, grabs and the XI2 event path.

import { XINPUT, XINPUT_ERROR } from 'rt:x11/server/protocol/xinput.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { apply_focus, resolve_warp } from 'rt:x11/server/core/input.js'
import {
  ANY_BUTTON,
  ANY_KEY,
  ANY_MODIFIER,
  grab_button,
  grab_key,
  grab_keyboard,
  grab_pointer,
  ungrab_button,
  ungrab_key,
  ungrab_keyboard,
  ungrab_pointer,
} from 'rt:x11/server/grabs.js'
import { KEYCODE_MAX, KEYCODE_MIN, TABLE } from 'rt:x11/server/keymap.js'
import { absolute_position, child_at } from 'rt:x11/server/windows.js'
import { fp1616, write_mods } from './xinput-wire.js'
import { deliver_xi2 } from './xinput-events.js'
import { write_device } from './xinput-device.js'
import { change_hierarchy } from './xinput-hierarchy.js'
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
const ALL_MASTER = 1
const BUTTONS = 5
const NEUTRAL_MODS = Object.freeze({ base: 0, latched: 0, locked: 0, effective: 0, group: 0, lockedGroup: 0 })
const NO_INPUT = Object.freeze({
  device_by_id: () => null,
  sync_pointer_cursor: () => null,
  warp: () => null,
  allow_events: () => null,
  keyboard_mods: () => NEUTRAL_MODS,
})

const input_of = (state) => state.hooks.ext?.input ?? NO_INPUT
const device_by_id = (state, id) => input_of(state).device_by_id(state, id)
const sync_pointer_cursor = (state) => input_of(state).sync_pointer_cursor(state)
const warp = (state, x, y) => input_of(state).warp(state, x, y)
const allow_input_events = (state, client, mode, device) => input_of(state).allow_events(state, client, mode, device)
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

const masters = (device) => device.use === 'master'
const selected_devices = (state, requested) => {
  if (requested === ALL_DEVICES) return state.input.devices
  if (requested === ALL_MASTER) return state.input.devices.filter(masters)
  return state.input.devices.filter((device) => device.id === requested)
}
const query_device = (ctx, r) => {
  const requested = r.u16()
  r.pad(2)
  if (requested !== ALL_DEVICES && requested !== ALL_MASTER && device_by_id(ctx.state, requested) === null)
    return bad_device(ctx, requested)
  const devices = selected_devices(ctx.state, requested)
  return ctx.reply(XINPUT.XIQueryDevice, (w) => {
    w.u16(devices.length).pad(22)
    for (const device of devices) write_device(w, ctx.state, device)
  })
}
const query_pointer = (ctx, r) => {
  const windowId = r.u32()
  r.u16()
  r.u16()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const state = ctx.state
  const pointer = state.input.pointer
  const origin = absolute_position(state, window)
  const winX = pointer.x - origin.x
  const winY = pointer.y - origin.y
  const mods = keyboard_mods(state)
  return ctx.reply(XINPUT.XIQueryPointer, (w) => {
    w.u32(state.screen.root).u32(child_at(state, window, winX, winY))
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
  const srcId = r.u32()
  const dstId = r.u32()
  const srcX = Math.round(r.i32() / 65536)
  const srcY = Math.round(r.i32() / 65536)
  const srcWidth = r.u16()
  const srcHeight = r.u16()
  const dstX = Math.round(r.i32() / 65536)
  const dstY = Math.round(r.i32() / 65536)
  const deviceid = r.u16()
  r.pad(2)
  if (device_by_id(ctx.state, deviceid) === null) return bad_device(ctx, deviceid)
  const src = srcId === 0 ? null : ctx.res(srcId, 'window')
  if (srcId !== 0 && src === null) return ctx.error(ERROR.Window, srcId)
  const dst = dstId === 0 ? null : ctx.res(dstId, 'window')
  if (dstId !== 0 && dst === null) return ctx.error(ERROR.Window, dstId)
  const target = resolve_warp(ctx.state, {
    src, dst, src_x: srcX, src_y: srcY, src_width: srcWidth, src_height: srcHeight, dst_x: dstX, dst_y: dstY,
  })
  if (target !== null) warp(ctx.state, target.x, target.y)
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
  const xiMask = []
  for (let i = 0; i < maskLen; i++) xiMask.push(r.u32())
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  const status = device.type === 'keyboard'
    ? grab_keyboard(ctx.state, {
      client: ctx.client, window, ownerEvents, pointerMode: pairedMode, keyboardMode: grabMode,
      time, xiMask, source: 'xi2', deviceid,
    })
    : grab_pointer(ctx.state, {
      client: ctx.client, window, ownerEvents, eventMask: 0, pointerMode: grabMode, keyboardMode: pairedMode,
      confineTo: 0, cursor, time, xiMask, source: 'xi2', deviceid,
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
const allow_events = (ctx, r) => {
  r.u32()
  const deviceid = r.u16()
  const mode = r.u8()
  r.pad(1)
  if (r.remaining >= 8) r.skip(8)
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  allow_input_events(ctx.state, ctx.client, mode, device)
  return null
}

const GRABTYPE_BUTTON = 0
const GRABTYPE_KEYCODE = 1
const XI_ANY_MODIFIER = 0x80000000

const passive_device_ok = (state, id) =>
  id === ALL_DEVICES || id === ALL_MASTER || device_by_id(state, id) !== null

const passive_modifiers = (modifiers) =>
  modifiers.length === 0 ? [0] : modifiers.map((modifier) => (modifier === XI_ANY_MODIFIER ? ANY_MODIFIER : modifier))

const install_passive = (ctx, grab, detail, grabType, modifiers) => {
  const entries = passive_modifiers(modifiers)
  for (const modifier of entries) {
    const record = {
      client: ctx.client,
      window: grab.window,
      code: detail === 0 ? (grabType === GRABTYPE_KEYCODE ? ANY_KEY : ANY_BUTTON) : detail,
      modifiers: modifier,
      ownerEvents: grab.ownerEvents === 1,
      eventMask: 0,
      pointerMode: grabType === GRABTYPE_KEYCODE ? grab.pairedMode : grab.grabMode,
      keyboardMode: grabType === GRABTYPE_KEYCODE ? grab.grabMode : grab.pairedMode,
      source: 'xi2',
      deviceid: grab.deviceid,
      xiMask: grab.xiMask,
      grabType,
    }
    if (grabType === GRABTYPE_BUTTON) grab_button(ctx.state, record)
    else if (grabType === GRABTYPE_KEYCODE) grab_key(ctx.state, record)
  }
}

const passive_grab = (ctx, r) => {
  r.u32()
  const window = r.u32()
  r.u32()
  const detail = r.u32()
  const deviceid = r.u16()
  const numModifiers = r.u16()
  const maskLen = r.u16()
  const grabType = r.u8()
  const grabMode = r.u8()
  const pairedMode = r.u8()
  const ownerEvents = r.u8()
  r.pad(2)
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  if (!passive_device_ok(ctx.state, deviceid)) return bad_device(ctx, deviceid)
  const xiMask = []
  for (let i = 0; i < maskLen; i++) xiMask.push(r.u32())
  const modifiers = []
  for (let i = 0; i < numModifiers; i++) modifiers.push(r.u32())
  install_passive(ctx, { window, grabMode, pairedMode, ownerEvents, xiMask, deviceid }, detail, grabType, modifiers)
  return ctx.reply(XINPUT.XIPassiveGrabDevice, (w) => {
    w.u16(numModifiers).pad(22)
    for (const modifier of modifiers) w.u32(modifier).u8(0).pad(3)
  })
}

const passive_ungrab = (ctx, r) => {
  const window = r.u32()
  const detail = r.i32()
  const deviceid = r.u16()
  const numModifiers = r.u16()
  const grabType = r.u8()
  r.pad(1)
  r.pad(2)
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  if (!passive_device_ok(ctx.state, deviceid)) return bad_device(ctx, deviceid)
  const modifiers = []
  for (let i = 0; i < numModifiers; i++) modifiers.push(r.u32())
  const entries = passive_modifiers(modifiers)
  const code = detail === 0 ? (grabType === GRABTYPE_KEYCODE ? ANY_KEY : ANY_BUTTON) : detail
  for (const modifier of entries) {
    if (grabType === GRABTYPE_BUTTON) ungrab_button(ctx.state, { client: ctx.client, window, code, modifiers: modifier, deviceid })
    else if (grabType === GRABTYPE_KEYCODE) ungrab_key(ctx.state, { client: ctx.client, window, code, modifiers: modifier, deviceid })
  }
  return null
}
