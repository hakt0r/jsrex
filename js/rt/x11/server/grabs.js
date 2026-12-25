// grabs — passive key and button grabs plus the active grabs a toolkit takes
// while a menu or dialog owns input. An active grab is consulted before passive
// grabs and ordinary focus delivery; without it a menu never sees its keys.
//
// Matching follows the X rule that Lock and Mod2 (Caps Lock and Num Lock) are
// ignored, so a grab keeps working with either key latched.

import { EVENT_MASK, GRAB_MODE, GRAB_STATUS, NOTIFY_MODE } from './protocol/opcodes.js'
import { key_event } from './protocol/events.js'
import { deliver_to_client } from './events.js'
import { absolute_position, child_at, is_viewable } from './windows.js'
import { notify_focus, notify_focus_in } from './core/input.js'
import { sync_pointer_focus } from './core/pointer-focus.js'
import { deliver_xi_grab } from './ext/xinput-events.js'

export const ANY_KEY = 0
export const ANY_BUTTON = 0
export const ANY_MODIFIER = 0x8000
const IGNORED_MODIFIERS = 0x02 | 0x10
const HALF_RANGE = 0x80000000

export const create_grabs = () => ({
  keys: [], buttons: [], key: null, button: null,
  keyboard: null, pointer: null,
  frozen: false, frozenBy: null, pending: [],
  keyboardFrozen: false, keyboardFrozenBy: null, keyboardPending: [],
  lastKeyboardTime: 0, lastPointerTime: 0,
})

const store = (state) => state.input.grabs ?? (state.input.grabs = create_grabs())

const live = (grab) => grab.client.closed !== true

const same_modifiers = (grab, modifiers) =>
  grab.modifiers === ANY_MODIFIER ||
  (grab.modifiers & ~IGNORED_MODIFIERS) === (modifiers & ~IGNORED_MODIFIERS)

const record_of = (state, id) => {
  const record = state.resources.get(id)
  return record === undefined ? null : record
}

const chain_of = (state, record) => {
  const chain = []
  let current = record
  while (current !== null && current !== undefined) {
    chain.push(current)
    current = current.parent === 0 ? null : record_of(state, current.parent)
  }
  return chain
}

const grab_device_matches = (grab, device) => {
  if (grab.source !== 'xi2' || grab.deviceid === undefined || grab.deviceid === null || !device) return true
  if (grab.deviceid === 0) return true
  if (grab.deviceid === 1) return device.master === true
  return grab.deviceid === device.deviceid || grab.deviceid === device.sourceid
}

const choose = (grabs, chain, code, anyCode, modifiers, device) => {
  let best = null
  let depth = Number.POSITIVE_INFINITY
  for (let index = 0; index < grabs.length; index++) {
    const grab = grabs[index]
    if (!live(grab)) continue
    if (grab.code !== anyCode && grab.code !== code) continue
    if (!same_modifiers(grab, modifiers)) continue
    if (!grab_device_matches(grab, device)) continue
    const found = chain.findIndex((record) => record.id === grab.window)
    if (found === -1) continue
    if (found < depth || (found === depth && best !== null)) {
      best = grab
      depth = found
    }
  }
  return best
}

const event_fields = (state, window, stateMask) => {
  const { x, y } = state.input.pointer
  const origin = absolute_position(state, window)
  return {
    time: state.time,
    root: state.screen.root,
    event: window.id,
    child: child_at(state, window, x - origin.x, y - origin.y),
    rootX: x,
    rootY: y,
    eventX: x - origin.x,
    eventY: y - origin.y,
    state: stateMask,
    sameScreen: true,
  }
}

const send_xi = (state, grab, type, detail, device) => {
  const kind = type === 2 || type === 3 ? 'key' : type === 4 || type === 5 ? 'button' : 'motion'
  const pressed = type === 2 || type === 4
  const event = {
    type: kind, pressed, time: state.time,
    ...(kind === 'key' ? { keycode: detail } : {}),
    ...(kind === 'button' ? { button: detail } : {}),
    ...(device ?? {}),
  }
  deliver_xi_grab(state, grab, event)
}

const send = (state, grab, type, detail, stateMask, device) => {
  const window = record_of(state, grab.window)
  if (window === null) return
  if (grab.source === 'xi2') return send_xi(state, grab, type, detail, device)
  const fields = event_fields(state, window, stateMask)
  deliver_to_client(grab.client, key_event(type, grab.client.sequence & 0xffff, { ...fields, keycode: detail }, grab.client.little))
}

export const grab_key = (state, grab) => {
  const record = record_of(state, grab.window)
  if (record === null || record.type !== 'window') return false
  const grabs = store(state)
  const existing = grabs.keys.findIndex((other) =>
    other.client === grab.client && other.window === grab.window &&
    other.code === grab.code && other.modifiers === grab.modifiers)
  if (existing === -1) grabs.keys.push(grab)
  else grabs.keys[existing] = grab
  return true
}

const ungrab_device_matches = (grab, deviceid) =>
  deviceid === undefined || deviceid === 0 || grab.source !== 'xi2' || grab.deviceid === undefined ||
  grab.deviceid === deviceid

export const ungrab_key = (state, { client, window, code, modifiers, deviceid }) => {
  const grabs = store(state)
  grabs.keys = grabs.keys.filter((grab) =>
    !(grab.client === client && (window === 0 || grab.window === window) &&
      (code === ANY_KEY || grab.code === code) &&
      (modifiers === ANY_MODIFIER || grab.modifiers === modifiers) &&
      ungrab_device_matches(grab, deviceid)))
}

export const grab_button = (state, grab) => {
  const record = record_of(state, grab.window)
  if (record === null || record.type !== 'window') return false
  const grabs = store(state)
  const existing = grabs.buttons.findIndex((other) =>
    other.client === grab.client && other.window === grab.window &&
    other.code === grab.code && other.modifiers === grab.modifiers)
  if (existing === -1) grabs.buttons.push(grab)
  else grabs.buttons[existing] = grab
  return true
}

export const ungrab_button = (state, { client, window, code, modifiers, deviceid }) => {
  const grabs = store(state)
  grabs.buttons = grabs.buttons.filter((grab) =>
    !(grab.client === client && (window === 0 || grab.window === window) &&
      (code === ANY_BUTTON || grab.code === code) &&
      (modifiers === ANY_MODIFIER || grab.modifiers === modifiers) &&
      ungrab_device_matches(grab, deviceid)))
}

const grabbed_window = (state, id) => {
  const record = record_of(state, id)
  return record === null || record.type !== 'window' ? null : record
}

const still_held = (state, grab) =>
  grab !== null && live(grab) && grabbed_window(state, grab.window) !== null

export const active_keyboard = (state) => {
  const grabs = store(state)
  if (!still_held(state, grabs.keyboard)) grabs.keyboard = null
  return grabs.keyboard
}

export const active_pointer = (state) => {
  const grabs = store(state)
  if (!still_held(state, grabs.pointer)) grabs.pointer = null
  return grabs.pointer
}

// X times are 32-bit milliseconds and may wrap, so ordering uses half-range
// distance rather than a plain comparison.
const at_or_after = (later, earlier) =>
  (((later >>> 0) - (earlier >>> 0)) >>> 0) < HALF_RANGE

const server_time = (state) => Math.max(state.time, Date.now()) >>> 0

const time_allowed = (state, time, last) =>
  time === 0 || (at_or_after(time, last) && at_or_after(server_time(state), time))

const grab_time = (state, time) => (time === 0 ? state.time >>> 0 : time >>> 0)

const viewable = (state, id) => {
  const window = grabbed_window(state, id)
  return window !== null && is_viewable(state, window)
}

const start_grab_focus = (state, window) =>
  notify_focus(state, state.input.keyboard.focus, window, NOTIFY_MODE.WhileGrabbed)

const end_grab_focus = (state, window) => {
  notify_focus(state, window, state.input.keyboard.focus, NOTIFY_MODE.Ungrab)
  notify_focus_in(state, state.input.keyboard.focus, NOTIFY_MODE.Normal)
}

const clear_keyboard_freeze = (grabs) => {
  grabs.keyboardFrozen = false
  grabs.keyboardFrozenBy = null
  grabs.keyboardPending = []
}

export const grab_keyboard = (state, {
  client, window, ownerEvents, pointerMode, keyboardMode, time, xiMask, source, deviceid,
}) => {
  if (!viewable(state, window)) return GRAB_STATUS.NotViewable
  const grabs = store(state)
  const held = active_keyboard(state)
  if (held !== null && held.client !== client) return GRAB_STATUS.AlreadyGrabbed
  if (!time_allowed(state, time, grabs.lastKeyboardTime)) return GRAB_STATUS.InvalidTime
  grabs.keyboard = {
    client, window, ownerEvents: ownerEvents !== 0, pointerMode, keyboardMode,
    time: grab_time(state, time), confineTo: 0, xiMask, source, deviceid,
  }
  grabs.key = null
  grabs.lastKeyboardTime = grabs.keyboard.time
  if (keyboardMode === GRAB_MODE.Sync) {
    grabs.keyboardFrozen = true
    grabs.keyboardFrozenBy = client
  } else if (grabs.keyboardFrozenBy === client) clear_keyboard_freeze(grabs)
  start_grab_focus(state, window)
  return GRAB_STATUS.Success
}

// A frozen pointer means a Sync grab queued its events. Taking a new grab or
// releasing one must thaw it, or the client that replaced the grab never sees
// another pointer event — an i3 floating drag dies exactly this way.
const thaw = (state) => {
  const grabs = store(state)
  grabs.frozen = false
  grabs.frozenBy = null
  grabs.pending = []
}

const clamp_to_confine = (state, id) => {
  if (id === 0) return
  const window = grabbed_window(state, id)
  if (window === null || !window.mapped) return
  const origin = absolute_position(state, window)
  const pointer = state.input.pointer
  const point = state.view?.active === true ? state.view.toLogical(pointer.x, pointer.y) : { x: pointer.x, y: pointer.y }
  const x = Math.min(origin.x + window.width - 1, Math.max(origin.x, point.x))
  const y = Math.min(origin.y + window.height - 1, Math.max(origin.y, point.y))
  if (x === point.x && y === point.y) return
  const physical = state.view?.active === true ? state.view.toPhysical(x, y) : { x, y }
  pointer.x = physical.x
  pointer.y = physical.y
}

export const grab_pointer = (state, {
  client, window, ownerEvents, eventMask, pointerMode, keyboardMode, confineTo, cursor, time, xiMask, source, deviceid,
}) => {
  if (!viewable(state, window)) return GRAB_STATUS.NotViewable
  const grabs = store(state)
  const held = active_pointer(state)
  if (held !== null && held.client !== client) return GRAB_STATUS.AlreadyGrabbed
  if (!time_allowed(state, time, grabs.lastPointerTime)) return GRAB_STATUS.InvalidTime
  const grab = {
    client, window, ownerEvents: ownerEvents !== 0, eventMask, pointerMode, keyboardMode,
    time: grab_time(state, time), confineTo, cursor, xiMask, source, deviceid,
  }
  grabs.pointer = grab
  grabs.button = null
  grabs.lastPointerTime = grab.time
  if (pointerMode === GRAB_MODE.Sync) {
    grabs.frozen = true
    grabs.frozenBy = client
  } else thaw(state)
  clamp_to_confine(state, confineTo)
  sync_pointer_focus(state, { mode: NOTIFY_MODE.Grab })
  return GRAB_STATUS.Success
}

const release_allowed = (grab, client, time) =>
  grab.client === client && (time === 0 || at_or_after(time, grab.time))

export const ungrab_keyboard = (state, { client, time }) => {
  const grabs = store(state)
  const held = active_keyboard(state)
  if (held === null || !release_allowed(held, client, time)) return
  grabs.keyboard = null
  if (grabs.keyboardFrozenBy === client) clear_keyboard_freeze(grabs)
  end_grab_focus(state, held.window)
}

export const ungrab_pointer = (state, { client, time }) => {
  const grabs = store(state)
  const held = active_pointer(state)
  if (held === null || !release_allowed(held, client, time)) return
  grabs.pointer = null
  if (grabs.frozenBy === client) thaw(state)
  sync_pointer_focus(state, { mode: NOTIFY_MODE.Ungrab })
}

// A closed client cannot send UngrabPointer, so its grabs are dropped eagerly;
// otherwise the pointer stays frozen on a window that no longer exists.
export const release_client_grabs = (state, client) => {
  const grabs = store(state)
  const keyboard = grabs.keyboard?.client === client ? grabs.keyboard : null
  const pointer = grabs.pointer?.client === client ? grabs.pointer : null
  grabs.keys = grabs.keys.filter((grab) => grab.client !== client)
  grabs.buttons = grabs.buttons.filter((grab) => grab.client !== client)
  for (const field of ['key', 'button', 'keyboard', 'pointer']) {
    if (grabs[field]?.client === client) grabs[field] = null
  }
  if (grabs.frozenBy === client) thaw(state)
  if (grabs.keyboardFrozenBy === client) clear_keyboard_freeze(grabs)
  if (pointer !== null) sync_pointer_focus(state, { mode: NOTIFY_MODE.Ungrab })
  if (keyboard !== null) end_grab_focus(state, keyboard.window)
}

export const change_active_pointer = (state, { client, cursor, eventMask, time }) => {
  const held = active_pointer(state)
  if (held === null || held.client !== client) return
  if (cursor !== 0) held.cursor = cursor
  held.eventMask = eventMask
  if (time !== 0) held.time = time >>> 0
}

export const replay_pointer = (state, client) => take_active(store(state), 'button', client)

export const replay_keyboard = (state, client) => take_active(store(state), 'key', client)

const take_active = (grabs, field, client) => {
  const grab = grabs[field]
  if (grab === null || grab.client !== client) return null
  grabs[field] = null
  return grab
}

export const grabbed_key = (state, grab, keycode, pressed, stateMask, device) =>
  send(state, grab, pressed ? 2 : 3, keycode, stateMask, device)

export const grabbed_button = (state, grab, code, pressed, stateMask, device) =>
  send(state, grab, pressed ? 4 : 5, code, stateMask, device)

const MOTION_BUTTON_BITS = [
  EVENT_MASK.Button1Motion,
  EVENT_MASK.Button2Motion,
  EVENT_MASK.Button3Motion,
  EVENT_MASK.Button4Motion,
  EVENT_MASK.Button5Motion,
]

export const pointer_motion_mask = (state) => {
  const buttons = state.input.pointer.buttons
  if (buttons === 0) return EVENT_MASK.PointerMotion
  let mask = EVENT_MASK.ButtonMotion
  for (let index = 0; index < MOTION_BUTTON_BITS.length; index++) {
    if ((buttons & (1 << index)) !== 0) mask |= MOTION_BUTTON_BITS[index]
  }
  return mask
}

export const grabbed_motion = (state, grab, stateMask, device) => {
  if (grab.source === 'xi2') {
    send(state, grab, 6, 0, stateMask, device)
    return true
  }
  if ((grab.eventMask & pointer_motion_mask(state)) === 0) return false
  send(state, grab, 6, 0, stateMask, device)
  return true
}

export const pointer_owned_by = (state, grab, window) =>
  grab.ownerEvents && window !== null && window.owner === grab.client.id

export const keyboard_frozen = (state) => store(state).keyboardFrozen === true

export const keyboard_frozen_for = (state, client) => {
  const grabs = store(state)
  return grabs.keyboardFrozen === true && grabs.keyboardFrozenBy === client
}

export const queue_key_event = (state, event) => store(state).keyboardPending.push(event)

export const thaw_keyboard = (state) => {
  const grabs = store(state)
  const pending = grabs.keyboardPending
  grabs.keyboardPending = []
  grabs.keyboardFrozen = false
  grabs.keyboardFrozenBy = null
  return pending
}

export const claim_key = (state, { code, pressed, modifiers, focus, stateMask, device }) => {
  const grabs = store(state)
  const active = grabs.key
  if (active !== null) {
    if (!live(active) || record_of(state, active.window) === null) grabs.key = null
    else if (active.code === code) {
      send(state, active, pressed ? 2 : 3, code, stateMask, device)
      if (!pressed) grabs.key = null
      return true
    }
  }
  if (!pressed) return false
  const grab = choose(grabs.keys, chain_of(state, focus), code, ANY_KEY, modifiers, device)
  if (grab === null) return false
  grabs.key = grab
  if (grab.keyboardMode === GRAB_MODE.Sync) {
    grabs.keyboardFrozen = true
    grabs.keyboardFrozenBy = grab.client
  }
  send(state, grab, 2, code, stateMask, device)
  return true
}

export const pointer_frozen = (state) => store(state).frozen === true

export const pointer_frozen_for = (state, client) => {
  const grabs = store(state)
  return grabs.frozen === true && grabs.frozenBy === client
}

export const queue_pointer_event = (state, event) => store(state).pending.push(event)

export const thaw_pointer = (state) => {
  const grabs = store(state)
  const pending = grabs.pending
  grabs.pending = []
  grabs.frozen = false
  grabs.frozenBy = null
  return pending
}

export const claim_button = (state, { code, pressed, modifiers, focus, stateMask, device }) => {
  const grabs = store(state)
  const active = grabs.button
  if (active !== null) {
    if (!live(active) || record_of(state, active.window) === null) grabs.button = null
    else if (active.code === code) {
      send(state, active, pressed ? 4 : 5, code, stateMask, device)
      if (!pressed) grabs.button = null
      return true
    }
  }
  if (!pressed) return false
  const grab = choose(grabs.buttons, chain_of(state, focus), code, ANY_BUTTON, modifiers, device)
  if (grab === null) return false
  grabs.button = grab
  if (grab.pointerMode === GRAB_MODE.Sync) {
    grabs.frozen = true
    grabs.frozenBy = grab.client
  }
  send(state, grab, 4, code, stateMask, device)
  return true
}
