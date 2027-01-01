import { XINPUT_EVENT } from 'rt:x11/server/protocol/xinput.js'
import { absolute_position } from 'rt:x11/server/windows.js'
import { fp1616, fp3232, write_mods } from './xinput-wire.js'
import {
  attached_source_id, core_master, keyboard_of, master_keyboard_id, master_pointer_id, pointer_of, resolve_master,
} from '../input/masters.js'

const NEUTRAL_MODS = Object.freeze({ base: 0, latched: 0, locked: 0, effective: 0, group: 0, lockedGroup: 0 })

const input_of = (state) => state.hooks.ext?.input ?? {}
export const pointer_window = (state, master = null) => input_of(state).pointer_window?.(state, master) ?? null
export const keyboard_mods = (state, master = null) => input_of(state).keyboard_mods?.(state, master) ?? NEUTRAL_MODS

export const pair_of_event = (state, event) => {
  if (event?.deviceid !== undefined && event?.deviceid !== null) return resolve_master(state, event.deviceid)
  return core_master(state)
}

export const live_pointer = (state, master = null) => pointer_of(state, master) ?? state.input.pointer

export const default_device = (state, master, keyboard) => ({
  deviceid: keyboard ? master_keyboard_id(state, master) : master_pointer_id(state, master),
  sourceid: attached_source_id(state, master, keyboard ? 'keyboard' : 'pointer'),
  master: true,
})

export const describe_event = (event) => {
  if (event.type === 'motion' || event.type === 'scroll') {
    return {
      bit: XINPUT_EVENT.Motion, type: XINPUT_EVENT.Motion,
      raw: XINPUT_EVENT.RawMotion, rawType: XINPUT_EVENT.RawMotion,
    }
  }
  if (event.type === 'button' && event.pressed) {
    return {
      bit: XINPUT_EVENT.ButtonPress, type: XINPUT_EVENT.ButtonPress,
      raw: XINPUT_EVENT.RawButtonPress, rawType: XINPUT_EVENT.RawButtonPress,
    }
  }
  if (event.type === 'button') {
    return {
      bit: XINPUT_EVENT.ButtonRelease, type: XINPUT_EVENT.ButtonRelease,
      raw: XINPUT_EVENT.RawButtonRelease, rawType: XINPUT_EVENT.RawButtonRelease,
    }
  }
  if (event.type === 'key' && event.pressed) {
    return {
      bit: XINPUT_EVENT.KeyPress, type: XINPUT_EVENT.KeyPress,
      raw: XINPUT_EVENT.RawKeyPress, rawType: XINPUT_EVENT.RawKeyPress,
    }
  }
  if (event.type === 'key') {
    return {
      bit: XINPUT_EVENT.KeyRelease, type: XINPUT_EVENT.KeyRelease,
      raw: XINPUT_EVENT.RawKeyRelease, rawType: XINPUT_EVENT.RawKeyRelease,
    }
  }
  return null
}

export const event_device = (state, event) => {
  const keyboard = event.type === 'key'
  const pair = pair_of_event(state, event)
  const fallback = default_device(state, pair, keyboard)
  return {
    deviceid: event.deviceid ?? fallback.deviceid ?? (keyboard ? 3 : 2),
    sourceid: event.sourceid ?? fallback.sourceid ?? (keyboard ? 5 : 4),
    master: event.master ?? true,
  }
}

export const focus_window = (state, master = null) => {
  const focus = (keyboard_of(state, master) ?? state.input.keyboard).focus
  return focus === 1 ? pointer_window(state, master) : focus === 0 ? null : state.resources.get(focus) ?? null
}

export const chain_of = (state, window) => {
  const chain = []
  for (let current = window; current != null; current = current.parent === 0 ? null : state.resources.get(current.parent)) chain.push(current)
  return chain
}

const event_detail = (event) => event.type === 'key' ? event.keycode : event.type === 'button' ? event.button : 0

const resolve_valuators = (event, x, y) => {
  if (Array.isArray(event.valuators)) return event.valuators
  if (event.type === 'scroll') {
    const values = []
    if (event.vertical !== undefined && event.vertical !== 0) values.push({ number: 2, value: event.vertical })
    if (event.horizontal !== undefined && event.horizontal !== 0) values.push({ number: 3, value: event.horizontal })
    return values
  }
  if (event.type === 'motion') return [{ number: 0, value: x }, { number: 1, value: y }]
  return []
}

const write_valuators = (w, valuators, values) => {
  if (valuators.length === 0) return
  const words = Math.floor(Math.max(...valuators.map((item) => item.number)) / 32) + 1
  const mask = new Uint32Array(words)
  for (const item of valuators) mask[item.number >> 5] |= 1 << (item.number & 31)
  for (const word of mask) w.u32(word)
  const sorted = [...valuators].sort((left, right) => left.number - right.number)
  for (const item of sorted) fp3232(w, values.get(item.number) ?? item.value ?? 0)
}

const valuator_words = (valuators) =>
  valuators.length === 0 ? 0 : Math.floor(Math.max(...valuators.map((item) => item.number)) / 32) + 1

export const device_event_body = (state, event, window, mods) => (w) => {
  const pair = pair_of_event(state, event)
  const pointer = live_pointer(state, pair)
  const x = event.x ?? pointer.x
  const y = event.y ?? pointer.y
  const origin = absolute_position(state, window)
  const winX = x - origin.x
  const winY = y - origin.y
  const motion = event.type === 'motion' || event.type === 'scroll'
  const buttons = event.type === 'key' ? 0 : 1
  const device = event_device(state, event)
  w.patch_u16(10, device.deviceid)
  w.patch_u32(12, event.time ?? state.time)
  w.patch_u32(16, event_detail(event))
  w.patch_u32(20, state.screen.root)
  w.patch_u32(24, window.id)
  w.patch_u32(28, 0)
  fp1616(w, x)
  fp1616(w, y)
  fp1616(w, winX)
  fp1616(w, winY)
  w.u16(buttons).u16(0).u16(device.sourceid).u16(0)
  w.u32(0)
  write_mods(w, mods)
  if (buttons === 1) w.u32(pointer.buttons)
  if (!motion) return
  const valuators = resolve_valuators(event, x, y)
  const values = new Map(valuators.map((item) => [item.number, item.value]))
  const words = valuator_words(valuators)
  w.patch_u16(50, words)
  write_valuators(w, valuators, values)
}

export const raw_event_body = (state, event) => (w) => {
  const motion = event.type === 'motion' || event.type === 'scroll'
  const device = event_device(state, event)
  const pair = pair_of_event(state, event)
  const pointer = live_pointer(state, pair)
  w.patch_u16(10, device.deviceid)
  w.patch_u32(12, event.time ?? state.time)
  w.patch_u32(16, event.type === 'key' ? event.keycode : event.button ?? 0)
  w.patch_u16(20, device.sourceid)
  w.patch_u16(22, 0)
  w.patch_u32(24, 0)
  w.patch_u32(28, 0)
  if (!motion) return
  const dx = event.dx ?? 0
  const dy = event.dy ?? 0
  const source = event.type === 'scroll' ? event : { type: 'motion', valuators: [{ number: 0, value: dx }, { number: 1, value: dy }] }
  const valuators = resolve_valuators(source, event.x ?? pointer.x, event.y ?? pointer.y)
  const values = new Map(valuators.map((item) => [item.number, item.value]))
  const words = valuator_words(valuators)
  w.patch_u16(22, words)
  write_valuators(w, valuators, values)
  const sorted = [...valuators].sort((left, right) => left.number - right.number)
  for (const item of sorted) fp3232(w, values.get(item.number) ?? 0)
}

export const enter_style_body = (state, window, mods, fields, master = null) => (w) => {
  const pointer = live_pointer(state, master)
  const origin = absolute_position(state, window)
  const rootX = fields.rootX ?? pointer.x
  const rootY = fields.rootY ?? pointer.y
  w.patch_u16(10, fields.deviceid ?? 2)
  w.patch_u32(12, fields.time ?? state.time)
  w.patch_u16(16, fields.sourceid ?? 4)
  w.patch_u16(18, fields.mode | (fields.detail << 8))
  w.patch_u32(20, state.screen.root)
  w.patch_u32(24, window.id)
  w.patch_u32(28, fields.child ?? 0)
  fp1616(w, rootX)
  fp1616(w, rootY)
  fp1616(w, fields.eventX ?? rootX - origin.x)
  fp1616(w, fields.eventY ?? rootY - origin.y)
  w.u8(1).u8(fields.focus ? 1 : 0).u16(1)
  write_mods(w, mods)
  w.u32(pointer.buttons)
}

export const focus_body = (state, window, mods, { detail, mode, focused, deviceid, sourceid }, master = null) =>
  enter_style_body(state, window, mods, { deviceid, sourceid, mode, detail, focus: focused ? 1 : 0 }, master)
