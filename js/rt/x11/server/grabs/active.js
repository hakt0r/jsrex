// active grabs — per-master pointer/keyboard grabs, freeze queues and replay
// state. An active grab is consulted before passive grabs and ordinary focus
// delivery; without it a menu never sees its keys.

import { EVENT_MASK, GRAB_MODE, GRAB_STATUS, NOTIFY_MODE } from '../protocol/opcodes.js'
import { key_event } from '../protocol/events.js'
import { deliver_to_client } from '../events.js'
import { absolute_position, child_at, is_viewable } from '../windows.js'
import { notify_focus, notify_focus_in } from '../core/input.js'
import { pointer_transition } from '../core/pointer-focus.js'
import { deliver_xi_grab } from '../ext/xinput-events.js'
import { is_core_master, keyboard_of, pointer_of, resolve_master } from '../input/masters.js'
import { ANY_BUTTON, ANY_KEY, choose, chain_of, create_passive, live, passive_of, record_of } from './passive.js'

const HALF_RANGE = 0x80000000

export const create_active_grabs = (passive = create_passive()) => {
  const grabs = {
    key: null,
    button: null,
    keyboard: null,
    pointer: null,
    frozen: false,
    frozenBy: null,
    pending: [],
    keyboardFrozen: false,
    keyboardFrozenBy: null,
    keyboardPending: [],
    lastKeyboardTime: 0,
    lastPointerTime: 0,
  }
  Object.defineProperties(grabs, {
    keys: {
      enumerable: true,
      configurable: true,
      get: () => passive.keys,
      set: (value) => { passive.keys = value },
    },
    buttons: {
      enumerable: true,
      configurable: true,
      get: () => passive.buttons,
      set: (value) => { passive.buttons = value },
    },
  })
  return grabs
}

export const active_of = (state, master = null) => {
  const resolved = resolve_master(state, master)
  if (resolved?.grabs !== undefined && resolved?.grabs !== null) return resolved.grabs
  const input = state.input
  if (input.grabs !== undefined && input.grabs !== null) return input.grabs
  const grabs = create_active_grabs(passive_of(state))
  input.grabs = grabs
  return grabs
}

const live_pointer = (state, master) => pointer_of(state, master) ?? state.input.pointer

const live_keyboard = (state, master) => keyboard_of(state, master) ?? state.input.keyboard

const event_fields = (state, window, stateMask, master = null) => {
  const { x, y } = live_pointer(state, master)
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

const send = (state, grab, type, detail, stateMask, device, master = null) => {
  const window = record_of(state, grab.window)
  if (window === null) return
  if (grab.source === 'xi2') return send_xi(state, grab, type, detail, device)
  if (!is_core_master(state, master)) return
  const fields = event_fields(state, window, stateMask, master)
  deliver_to_client(grab.client, key_event(type, grab.client.sequence & 0xffff, { ...fields, keycode: detail }, grab.client.little))
}

const grabbed_window = (state, id) => {
  const record = record_of(state, id)
  return record === null || record.type !== 'window' ? null : record
}

const still_held = (state, grab) =>
  grab !== null && live(grab) && grabbed_window(state, grab.window) !== null

export const active_keyboard = (state, master = null) => {
  const grabs = active_of(state, master)
  if (!still_held(state, grabs.keyboard)) grabs.keyboard = null
  return grabs.keyboard
}

export const active_pointer = (state, master = null) => {
  const grabs = active_of(state, master)
  if (!still_held(state, grabs.pointer)) grabs.pointer = null
  return grabs.pointer
}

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

const start_grab_focus = (state, window, master = null) =>
  notify_focus(state, live_keyboard(state, master).focus, window, NOTIFY_MODE.WhileGrabbed, master)

const end_grab_focus = (state, window, master = null) => {
  const keyboard = live_keyboard(state, master)
  notify_focus(state, window, keyboard.focus, NOTIFY_MODE.Ungrab, master)
  notify_focus_in(state, keyboard.focus, NOTIFY_MODE.Normal, master)
}

const clear_keyboard_freeze = (grabs) => {
  grabs.keyboardFrozen = false
  grabs.keyboardFrozenBy = null
  grabs.keyboardPending = []
}

export const grab_keyboard = (state, {
  client, window, ownerEvents, pointerMode, keyboardMode, time, xiMask, source, deviceid,
}, master = null) => {
  if (!viewable(state, window)) return GRAB_STATUS.NotViewable
  const grabs = active_of(state, master)
  const held = active_keyboard(state, master)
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
  start_grab_focus(state, window, master)
  return GRAB_STATUS.Success
}

const thaw = (state, master = null) => {
  const grabs = active_of(state, master)
  grabs.frozen = false
  grabs.frozenBy = null
  grabs.pending = []
}

const clamp_to_confine = (state, id, master = null) => {
  if (id === 0) return
  const window = grabbed_window(state, id)
  if (window === null || !window.mapped) return
  const origin = absolute_position(state, window)
  const pointer = live_pointer(state, master)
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
}, master = null) => {
  if (!viewable(state, window)) return GRAB_STATUS.NotViewable
  const grabs = active_of(state, master)
  const held = active_pointer(state, master)
  if (held !== null && held.client !== client) return GRAB_STATUS.AlreadyGrabbed
  if (!time_allowed(state, time, grabs.lastPointerTime)) return GRAB_STATUS.InvalidTime
  const grab = {
    client, window, ownerEvents: ownerEvents !== 0, eventMask, pointerMode, keyboardMode,
    time: grab_time(state, time), confineTo, cursor, xiMask, source, deviceid,
  }
  const previous = held === null ? null : grabbed_window(state, held.window)
  const target = grabbed_window(state, window)
  clamp_to_confine(state, confineTo, master)
  pointer_transition(state, previous, target, { mode: NOTIFY_MODE.Grab, master })
  grabs.pointer = grab
  grabs.button = null
  grabs.lastPointerTime = grab.time
  if (pointerMode === GRAB_MODE.Sync) {
    grabs.frozen = true
    grabs.frozenBy = client
  } else thaw(state, master)
  return GRAB_STATUS.Success
}

const release_allowed = (grab, client, time) =>
  grab.client === client && (time === 0 || at_or_after(time, grab.time))

export const ungrab_keyboard = (state, { client, time }, master = null) => {
  const grabs = active_of(state, master)
  const held = active_keyboard(state, master)
  if (held === null || !release_allowed(held, client, time)) return
  grabs.keyboard = null
  if (grabs.keyboardFrozenBy === client) clear_keyboard_freeze(grabs)
  if (grabs.pointer === null && grabs.frozenBy === client) thaw(state, master)
  end_grab_focus(state, held.window, master)
}

export const ungrab_pointer = (state, { client, time }, master = null) => {
  const grabs = active_of(state, master)
  const held = active_pointer(state, master)
  if (held === null || !release_allowed(held, client, time)) return
  const previous = grabbed_window(state, held.window)
  grabs.pointer = null
  if (grabs.frozenBy === client) thaw(state, master)
  if (grabs.keyboard === null && grabs.keyboardFrozenBy === client) clear_keyboard_freeze(grabs)
  pointer_transition(state, previous, null, { mode: NOTIFY_MODE.Ungrab, master })
}

export const release_client_grabs = (state, client, master = null) => {
  const grabs = active_of(state, master)
  const keyboard = grabs.keyboard?.client === client ? grabs.keyboard : null
  const pointer = grabs.pointer?.client === client ? grabs.pointer : null
  const previous = pointer === null ? null : grabbed_window(state, pointer.window)
  for (const field of ['key', 'button', 'keyboard', 'pointer']) {
    if (grabs[field]?.client === client) grabs[field] = null
  }
  if (grabs.frozenBy === client) thaw(state, master)
  if (grabs.keyboardFrozenBy === client) clear_keyboard_freeze(grabs)
  if (pointer !== null) pointer_transition(state, previous, null, { mode: NOTIFY_MODE.Ungrab, master })
  if (keyboard !== null) end_grab_focus(state, keyboard.window, master)
}

export const change_active_pointer = (state, { client, cursor, eventMask, time }, master = null) => {
  const held = active_pointer(state, master)
  if (held === null || held.client !== client) return
  if (cursor !== 0) held.cursor = cursor
  held.eventMask = eventMask
  if (time !== 0) held.time = time >>> 0
}

const take_active = (grabs, field, client) => {
  const grab = grabs[field]
  if (grab === null || grab.client !== client) return null
  grabs[field] = null
  return grab
}

export const replay_pointer = (state, client, master = null) =>
  take_active(active_of(state, master), 'button', client)

export const replay_keyboard = (state, client, master = null) =>
  take_active(active_of(state, master), 'key', client)

export const grabbed_key = (state, grab, keycode, pressed, stateMask, device, master = null) =>
  send(state, grab, pressed ? 2 : 3, keycode, stateMask, device, master)

export const grabbed_button = (state, grab, code, pressed, stateMask, device, master = null) =>
  send(state, grab, pressed ? 4 : 5, code, stateMask, device, master)

const MOTION_BUTTON_BITS = [
  EVENT_MASK.Button1Motion,
  EVENT_MASK.Button2Motion,
  EVENT_MASK.Button3Motion,
  EVENT_MASK.Button4Motion,
  EVENT_MASK.Button5Motion,
]

export const pointer_motion_mask = (state, master = null) => {
  const buttons = live_pointer(state, master).buttons
  if (buttons === 0) return EVENT_MASK.PointerMotion
  let mask = EVENT_MASK.ButtonMotion
  for (let index = 0; index < MOTION_BUTTON_BITS.length; index++) {
    if ((buttons & (1 << index)) !== 0) mask |= MOTION_BUTTON_BITS[index]
  }
  return mask
}

export const grabbed_motion = (state, grab, stateMask, device, master = null) => {
  if (grab.source === 'xi2') {
    send(state, grab, 6, 0, stateMask, device, master)
    return true
  }
  if ((grab.eventMask & pointer_motion_mask(state, master)) === 0) return false
  send(state, grab, 6, 0, stateMask, device, master)
  return true
}

export const pointer_owned_by = (state, grab, window) =>
  grab.ownerEvents && window !== null && window.owner === grab.client.id

export const keyboard_frozen = (state, master = null) => active_of(state, master).keyboardFrozen === true

export const keyboard_frozen_for = (state, client, master = null) => {
  const grabs = active_of(state, master)
  return grabs.keyboardFrozen === true && grabs.keyboardFrozenBy === client
}

export const queue_key_event = (state, event, master = null) =>
  active_of(state, master).keyboardPending.push(event)

export const thaw_keyboard = (state, master = null) => {
  const grabs = active_of(state, master)
  const pending = grabs.keyboardPending
  grabs.keyboardPending = []
  grabs.keyboardFrozen = false
  grabs.keyboardFrozenBy = null
  return pending
}

export const claim_key = (state, { code, pressed, modifiers, focus, stateMask, device }, master = null) => {
  const grabs = active_of(state, master)
  const active = grabs.key
  if (active !== null) {
    if (!live(active) || record_of(state, active.window) === null) grabs.key = null
    else if (active.code === code) {
      send(state, active, pressed ? 2 : 3, code, stateMask, device, master)
      if (!pressed) grabs.key = null
      return true
    }
  }
  if (!pressed) return false
  const grab = choose(passive_of(state).keys, chain_of(state, focus), code, ANY_KEY, modifiers, device)
  if (grab === null) return false
  grabs.key = grab
  if (grab.keyboardMode === GRAB_MODE.Sync) {
    grabs.keyboardFrozen = true
    grabs.keyboardFrozenBy = grab.client
  }
  send(state, grab, 2, code, stateMask, device, master)
  return true
}

export const pointer_frozen = (state, master = null) => active_of(state, master).frozen === true

export const pointer_frozen_for = (state, client, master = null) => {
  const grabs = active_of(state, master)
  return grabs.frozen === true && grabs.frozenBy === client
}

export const queue_pointer_event = (state, event, master = null) =>
  active_of(state, master).pending.push(event)

export const thaw_pointer = (state, master = null) => {
  const grabs = active_of(state, master)
  const pending = grabs.pending
  grabs.pending = []
  grabs.frozen = false
  grabs.frozenBy = null
  return pending
}

export const claim_button = (state, { code, pressed, modifiers, focus, stateMask, device }, master = null) => {
  const grabs = active_of(state, master)
  const active = grabs.button
  if (active !== null) {
    if (!live(active) || record_of(state, active.window) === null) grabs.button = null
    else if (active.code === code) {
      send(state, active, pressed ? 4 : 5, code, stateMask, device, master)
      if (!pressed) grabs.button = null
      return true
    }
  }
  if (!pressed) return false
  const grab = choose(passive_of(state).buttons, chain_of(state, focus), code, ANY_BUTTON, modifiers, device)
  if (grab === null) return false
  grabs.button = grab
  if (grab.pointerMode === GRAB_MODE.Sync) {
    grabs.frozen = true
    grabs.frozenBy = grab.client
  }
  send(state, grab, 4, code, stateMask, device, master)
  return true
}
