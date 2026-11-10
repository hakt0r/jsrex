// XInputExtension — the XI2 device, raw and enter/leave event path.

import { XINPUT_EVENT, XI2_EVENT_MASK } from 'rt:x11/server/protocol/xinput.js'
import { generic_event } from 'rt:x11/server/protocol/events.js'
import { absolute_position } from 'rt:x11/server/windows.js'
import { fp1616, fp3232, has_event, write_mods } from './xinput-wire.js'

const NEUTRAL_MODS = Object.freeze({ base: 0, latched: 0, locked: 0, effective: 0, group: 0, lockedGroup: 0 })

const input_of = (state) => state.hooks.ext?.input ?? {}
const pointer_window = (state) => input_of(state).pointer_window?.(state) ?? null
const keyboard_mods = (state) => input_of(state).keyboard_mods?.(state) ?? NEUTRAL_MODS

const describe_event = (event) => {
  if (event.type === 'motion') return { bit: 1 << 6, type: XINPUT_EVENT.Motion, raw: 1 << 17, rawType: XINPUT_EVENT.RawMotion }
  if (event.type === 'button' && event.pressed) return { bit: 1 << 4, type: XINPUT_EVENT.ButtonPress, raw: 1 << 15, rawType: XINPUT_EVENT.RawButtonPress }
  if (event.type === 'button') return { bit: 1 << 5, type: XINPUT_EVENT.ButtonRelease, raw: 1 << 16, rawType: XINPUT_EVENT.RawButtonRelease }
  if (event.type === 'key' && event.pressed) return { bit: 1 << 2, type: XINPUT_EVENT.KeyPress, raw: 1 << 13, rawType: XINPUT_EVENT.RawKeyPress }
  if (event.type === 'key') return { bit: 1 << 3, type: XINPUT_EVENT.KeyRelease, raw: 1 << 14, rawType: XINPUT_EVENT.RawKeyRelease }
  return null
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

const device_event_body = (state, event, window, mods) => (w) => {
  const pointer = state.input.pointer
  const x = event.x ?? pointer.x
  const y = event.y ?? pointer.y
  const origin = absolute_position(state, window)
  const winX = x - origin.x
  const winY = y - origin.y
  const motion = event.type === 'motion'
  const buttons = event.type === 'key' ? 0 : 1
  w.patch_u16(10, event.deviceid ?? (event.type === 'key' ? 3 : 2))
  w.patch_u32(12, event.time ?? state.time)
  w.patch_u32(16, event_detail(event))
  w.patch_u32(20, state.screen.root)
  w.patch_u32(24, window.id)
  w.patch_u32(28, 0)
  fp1616(w, x)
  fp1616(w, y)
  fp1616(w, winX)
  fp1616(w, winY)
  const sourceid = event.sourceid ?? (event.type === 'key' ? 5 : 4)
  w.u16(buttons).u16(motion ? 1 : 0).u16(sourceid).u16(0)
  w.u32(0)
  write_mods(w, mods)
  if (buttons === 1) w.u32(pointer.buttons)
  if (motion) {
    w.u32(0x3)
    fp3232(w, winX)
    fp3232(w, winY)
  }
}

const raw_event_body = (state, event) => (w) => {
  const motion = event.type === 'motion'
  w.patch_u16(10, event.deviceid ?? (event.type === 'key' ? 3 : 2))
  w.patch_u32(12, event.time ?? state.time)
  w.patch_u32(16, event.type === 'key' ? event.keycode : event.button ?? 0)
  w.patch_u16(20, event.sourceid ?? (event.type === 'key' ? 5 : 4))
  w.patch_u16(22, motion ? 1 : 0).patch_u32(24, 0).patch_u32(28, 0)
  if (!motion) return
  const x = event.x ?? state.input.pointer.x
  const y = event.y ?? state.input.pointer.y
  w.u32(0x3)
  fp3232(w, x)
  fp3232(w, y)
  fp3232(w, x)
  fp3232(w, y)
}

const active_grab = (state, field) => {
  const grab = state.input.grabs?.[field] ?? null
  if (grab === null || grab.client.closed === true) return null
  const window = state.resources.get(grab.window) ?? null
  return window?.type === 'window' ? { grab, window } : null
}

// A grab owns the device: the grab client is the only audience until it ends,
// even for toolkits that only select the XI2 event masks. owner-events only
// redirects to the focus when that focus already belongs to the grab client.
const grab_target = (state, event, focus) => {
  const held = active_grab(state, event.type === 'key' ? 'keyboard' : 'pointer')
  if (held === null) return null
  if (held.grab.ownerEvents === true && focus !== null && focus.owner === held.grab.client.id) return null
  return held.window
}

const enter_style_body = (state, window, mods,
  { deviceid, sourceid, mode, detail, focus, time = state.time }) => (w) => {
  const pointer = state.input.pointer
  const origin = absolute_position(state, window)
  w.patch_u16(10, deviceid)
  w.patch_u32(12, time)
  w.patch_u16(16, sourceid)
  w.patch_u16(18, mode | (detail << 8))
  w.patch_u32(20, state.screen.root)
  w.patch_u32(24, window.id)
  w.patch_u32(28, 0)
  fp1616(w, pointer.x)
  fp1616(w, pointer.y)
  fp1616(w, pointer.x - origin.x)
  fp1616(w, pointer.y - origin.y)
  w.u8(1).u8(focus).u16(1)
  write_mods(w, mods)
  w.u32(pointer.buttons)
}

const enter_body = (state, event, window, entered, mods) =>
  enter_style_body(state, window, mods, {
    deviceid: event.deviceid ?? 2,
    sourceid: event.sourceid ?? 4,
    mode: 0,
    detail: entered ? 0 : 3,
    focus: entered ? 1 : 0,
    time: event.time ?? state.time,
  })

const focus_body = (state, window, mods, { detail, mode, focused }) =>
  enter_style_body(state, window, mods, { deviceid: 3, sourceid: 5, mode, detail, focus: focused ? 1 : 0 })

export const deliver_xi_focus = (state, window, focused, detail, mode) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const bit = focused ? XI2_EVENT_MASK.FocusIn : XI2_EVENT_MASK.FocusOut
  const eventType = focused ? XINPUT_EVENT.FocusIn : XINPUT_EVENT.FocusOut
  const mods = keyboard_mods(state)
  for (const client of state.clients) {
    if (client.closed) continue
    const masks = state.xiSelections?.get(`${client.id}:${window.id}`)
    if (masks === undefined || !has_event(masks, bit)) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType, body: focus_body(state, window, mods, { detail, mode, focused }) }, client.little))
  }
}

const dispatch_xi = (state, target, bit, eventType, format) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const chain = chain_of(state, target)
  const mods = keyboard_mods(state)
  for (const client of state.clients) {
    if (client.closed) continue
    for (const window of chain) {
      const masks = state.xiSelections.get(`${client.id}:${window.id}`)
      if (masks === undefined || !has_event(masks, bit)) continue
      client.out.push(generic_event(client.sequence & 0xffff,
        { extension: entry.major, eventType, body: format(window, mods) }, client.little))
      break
    }
  }
}

// GTK4 tracks the pointer's surface from XI2 Enter/Leave, not from core events;
// without them a click reaches GDK but no widget under the pointer is picked.
const sync_pointer_boundary = (state, event) => {
  const current = pointer_window(state)
  const previous = state.xiPointerWindow == null ? null : state.resources.get(state.xiPointerWindow) ?? null
  if ((previous?.id ?? null) === (current?.id ?? null)) return
  if (previous !== null) {
    dispatch_xi(state, previous, XI2_EVENT_MASK.Leave, XINPUT_EVENT.Leave,
      (window, mods) => enter_body(state, event, window, false, mods))
  }
  if (current !== null) {
    dispatch_xi(state, current, XI2_EVENT_MASK.Enter, XINPUT_EVENT.Enter,
      (window, mods) => enter_body(state, event, window, true, mods))
  }
  state.xiPointerWindow = current?.id ?? null
}

const has_raw_selection = (state, client, bit) => {
  for (const [key, masks] of state.xiSelections ?? []) {
    if (!key.startsWith(`${client.id}:`)) continue
    if (has_event(masks, bit)) return true
  }
  return false
}

export const deliver_xi2 = (state, event) => {
  const entry = state.byName?.get('XInputExtension')
  const selections = state.xiSelections
  const kind = describe_event(event)
  if (entry === undefined || selections === undefined || kind === null) return
  if (event.type === 'motion' || event.type === 'button') sync_pointer_boundary(state, event)
  const focus = event.type === 'key' ? focus_window(state) : pointer_window(state)
  const target = grab_target(state, event, focus) ?? focus
  dispatch_xi(state, target, kind.bit, kind.type, (window, mods) => device_event_body(state, event, window, mods))
  for (const client of state.clients) {
    if (client.closed) continue
    if (has_raw_selection(state, client, kind.raw)) {
      client.out.push(generic_event(client.sequence & 0xffff,
        { extension: entry.major, eventType: kind.rawType, body: raw_event_body(state, event) }, client.little))
    }
  }
}
