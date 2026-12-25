// XInputExtension — the XI2 device, raw, grab and hierarchy event path.

import { XINPUT_EVENT } from 'rt:x11/server/protocol/xinput.js'
import { EVENT } from 'rt:x11/server/protocol/opcodes.js'
import { generic_event } from 'rt:x11/server/protocol/events.js'
import { absolute_position } from 'rt:x11/server/windows.js'
import { fp1616, fp3232, has_event, mask_has, write_mods } from './xinput-wire.js'
import { classes_of, write_classes } from './xinput-device.js'

const NEUTRAL_MODS = Object.freeze({ base: 0, latched: 0, locked: 0, effective: 0, group: 0, lockedGroup: 0 })

const input_of = (state) => state.hooks.ext?.input ?? {}
const pointer_window = (state) => input_of(state).pointer_window?.(state) ?? null
const keyboard_mods = (state) => input_of(state).keyboard_mods?.(state) ?? NEUTRAL_MODS

const describe_event = (event) => {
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

const event_device = (event) => {
  const keyboard = event.type === 'key'
  return {
    deviceid: event.deviceid ?? (keyboard ? 3 : 2),
    sourceid: event.sourceid ?? (keyboard ? 5 : 4),
    master: event.master ?? true,
  }
}

const focus_window = (state) => {
  const focus = state.input.keyboard.focus
  return focus === 1 ? pointer_window(state) : focus === 0 ? null : state.resources.get(focus) ?? null
}

const chain_of = (state, window) => {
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

const device_event_body = (state, event, window, mods) => (w) => {
  const pointer = state.input.pointer
  const x = event.x ?? pointer.x
  const y = event.y ?? pointer.y
  const origin = absolute_position(state, window)
  const winX = x - origin.x
  const winY = y - origin.y
  const motion = event.type === 'motion' || event.type === 'scroll'
  const buttons = event.type === 'key' ? 0 : 1
  const device = event_device(event)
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

const raw_event_body = (state, event) => (w) => {
  const motion = event.type === 'motion' || event.type === 'scroll'
  const device = event_device(event)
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
  const valuators = resolve_valuators(source, event.x ?? state.input.pointer.x, event.y ?? state.input.pointer.y)
  const values = new Map(valuators.map((item) => [item.number, item.value]))
  const words = valuator_words(valuators)
  w.patch_u16(22, words)
  write_valuators(w, valuators, values)
  const sorted = [...valuators].sort((left, right) => left.number - right.number)
  for (const item of sorted) fp3232(w, values.get(item.number) ?? 0)
}

const active_grab = (state, field) => {
  const grab = state.input.grabs?.[field] ?? null
  if (grab === null || grab.client.closed === true) return null
  const window = state.resources.get(grab.window) ?? null
  return window?.type === 'window' ? { grab, window } : null
}

const grab_target = (state, event, focus) => {
  const held = active_grab(state, event.type === 'key' ? 'keyboard' : 'pointer')
  if (held === null) return null
  if (held.grab.ownerEvents === true && focus !== null && focus.owner === held.grab.client.id) return null
  return held.window
}

const enter_style_body = (state, window, mods, fields) => (w) => {
  const pointer = state.input.pointer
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

const focus_body = (state, window, mods, { detail, mode, focused }) =>
  enter_style_body(state, window, mods, { deviceid: 3, sourceid: 5, mode, detail, focus: focused ? 1 : 0 })

const xi_selected = (state, client, window, bit, device) => {
  const masks = state.xiSelections?.get(`${client.id}:${window.id}`)
  return masks !== undefined && has_event(masks, bit, device)
}

const raw_selected = (state, client, bit, device) => {
  for (const [key, masks] of state.xiSelections ?? []) {
    if (!key.startsWith(`${client.id}:`)) continue
    if (has_event(masks, bit, device)) return true
  }
  return false
}

const hierarchy_selected = (state, client, bit, contexts) => {
  for (const [key, masks] of state.xiSelections ?? []) {
    if (!key.startsWith(`${client.id}:`)) continue
    if (contexts.some((context) => has_event(masks, bit, context))) return true
  }
  return false
}

export const deliver_xi_focus = (state, window, focused, detail, mode) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const bit = focused ? XINPUT_EVENT.FocusIn : XINPUT_EVENT.FocusOut
  const eventType = bit
  const mods = keyboard_mods(state)
  const device = { deviceid: 3, sourceid: 5, master: true }
  for (const client of state.clients) {
    if (client.closed || !xi_selected(state, client, window, bit, device)) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType, body: focus_body(state, window, mods, { detail, mode, focused }) }, client.little))
  }
}

const dispatch_xi = (state, target, bit, eventType, format, device) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const chain = chain_of(state, target)
  const mods = keyboard_mods(state)
  for (const client of state.clients) {
    if (client.closed) continue
    for (const window of chain) {
      if (!xi_selected(state, client, window, bit, device)) continue
      client.out.push(generic_event(client.sequence & 0xffff,
        { extension: entry.major, eventType, body: format(window, mods) }, client.little))
      break
    }
  }
}

export const deliver_xi_crossings = (state, plan, { time = state.time } = {}) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const mods = keyboard_mods(state)
  const device = { deviceid: 2, sourceid: 4, master: true }
  for (const crossing of plan) {
    const enter = crossing.type === EVENT.EnterNotify
    const bit = enter ? XINPUT_EVENT.Enter : XINPUT_EVENT.Leave
    const eventType = bit
    const body = enter_style_body(state, crossing.window, mods, {
      deviceid: 2,
      sourceid: 4,
      mode: crossing.mode,
      detail: crossing.detail,
      focus: crossing.focus,
      child: crossing.child,
      rootX: crossing.rootX,
      rootY: crossing.rootY,
      eventX: crossing.eventX,
      eventY: crossing.eventY,
      time,
    })
    for (const client of state.clients) {
      if (client.closed || !xi_selected(state, client, crossing.window, bit, device)) continue
      client.out.push(generic_event(client.sequence & 0xffff, { extension: entry.major, eventType, body }, client.little))
    }
  }
}

export const deliver_xi2 = (state, event) => {
  const entry = state.byName?.get('XInputExtension')
  const selections = state.xiSelections
  const kind = describe_event(event)
  if (entry === undefined || selections === undefined || kind === null) return
  const focus = event.type === 'key' ? focus_window(state) : pointer_window(state)
  const target = grab_target(state, event, focus) ?? focus
  const device = event_device(event)
  dispatch_xi(state, target, kind.bit, kind.type, (window, mods) => device_event_body(state, event, window, mods), device)
  for (const client of state.clients) {
    if (client.closed) continue
    if (raw_selected(state, client, kind.raw, device)) {
      client.out.push(generic_event(client.sequence & 0xffff,
        { extension: entry.major, eventType: kind.rawType, body: raw_event_body(state, event) }, client.little))
    }
  }
}

const grab_bit_for = (event) => {
  if (event.type === 'key') return event.pressed ? XINPUT_EVENT.KeyPress : XINPUT_EVENT.KeyRelease
  if (event.type === 'button') return event.pressed ? XINPUT_EVENT.ButtonPress : XINPUT_EVENT.ButtonRelease
  return XINPUT_EVENT.Motion
}

export const deliver_xi_grab = (state, grab, event) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined || grab.client?.closed === true) return
  const bit = grab_bit_for(event)
  if (Array.isArray(grab.xiMask) && grab.xiMask.length > 0 && !mask_has(grab.xiMask, bit)) return
  const window = state.resources.get(grab.window) ?? null
  if (window?.type !== 'window') return
  const mods = keyboard_mods(state)
  const device = event_device(event)
  const body = device_event_body(state, { ...event, deviceid: device.deviceid, sourceid: device.sourceid }, window, mods)
  grab.client.out.push(generic_event(grab.client.sequence & 0xffff,
    { extension: entry.major, eventType: bit, body }, grab.client.little))
}

const info_fields = (info) => ({
  deviceid: info.deviceid,
  attachment: info.attachment ?? 0,
  use: info.use ?? 0,
  enabled: info.enabled === false ? 0 : 1,
  flags: info.flags ?? 0,
})

export const deliver_xi_hierarchy = (state, flags, infos = []) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const contexts = [{ deviceid: 0, sourceid: 0, master: true }]
  for (const info of infos) {
    contexts.push({ deviceid: info.deviceid, sourceid: undefined, master: true })
    if ((info.attachment ?? 0) !== 0) contexts.push({ deviceid: info.attachment, sourceid: undefined, master: true })
  }
  const body = (w) => {
    w.patch_u16(10, 0)
    w.patch_u32(12, state.time >>> 0)
    w.patch_u32(16, flags)
    w.patch_u16(20, infos.length)
    w.patch_u16(22, 0)
    for (const info of infos) {
      const fields = info_fields(info)
      w.u16(fields.deviceid).u16(fields.attachment).u8(fields.use).u8(fields.enabled).u16(0).u32(fields.flags)
    }
  }
  for (const client of state.clients) {
    if (client.closed || !hierarchy_selected(state, client, XINPUT_EVENT.HierarchyChanged, contexts)) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType: XINPUT_EVENT.HierarchyChanged, body }, client.little))
  }
}

export const deliver_xi_device_changed = (state, device, masterId) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const classes = classes_of(state, device)
  const context = { deviceid: masterId, sourceid: device.id, master: true }
  const body = (w) => {
    w.patch_u16(10, masterId)
    w.patch_u32(12, state.time >>> 0)
    w.patch_u16(16, classes.length)
    w.patch_u16(18, device.id)
    w.patch_u32(20, 2)
    write_classes(w, state, device)
  }
  for (const client of state.clients) {
    if (client.closed || !hierarchy_selected(state, client, XINPUT_EVENT.DeviceChanged, [context])) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType: XINPUT_EVENT.DeviceChanged, body }, client.little))
  }
}

export const deliver_xi_property = (state, device, property, what) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const contexts = [{ deviceid: device.id, sourceid: device.id, master: true }]
  if (device.attachment !== undefined && device.attachment !== 0) {
    contexts.push({ deviceid: device.attachment, sourceid: device.id, master: true })
  }
  const body = (w) => {
    w.patch_u16(10, device.id)
    w.patch_u32(12, state.time >>> 0)
    w.patch_u32(16, property)
    w.patch_u32(20, what)
  }
  for (const client of state.clients) {
    if (client.closed || !hierarchy_selected(state, client, XINPUT_EVENT.PropertyEvent, contexts)) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType: XINPUT_EVENT.PropertyEvent, body }, client.little))
  }
}
