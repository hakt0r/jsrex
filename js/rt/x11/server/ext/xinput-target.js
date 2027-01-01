import { XINPUT_ERROR } from 'rt:x11/server/protocol/xinput.js'
import { core_master, master_for_keyboard, master_for_pointer } from 'rt:x11/server/input/masters.js'

export const BAD_DEVICE = XINPUT_ERROR.BadDevice
export const bad_device = (ctx, id) => ctx.error(ctx.extension.firstError + BAD_DEVICE, id)
export const ALL_DEVICES = 0
export const ALL_MASTER = 1
export const BUTTONS = 5
const NEUTRAL_MODS = Object.freeze({ base: 0, latched: 0, locked: 0, effective: 0, group: 0, lockedGroup: 0 })
const NO_INPUT = Object.freeze({
  device_by_id: () => null,
  sync_pointer_cursor: () => null,
  warp: () => null,
  allow_events: () => null,
  keyboard_mods: () => NEUTRAL_MODS,
})

const input_of = (state) => state.hooks.ext?.input ?? NO_INPUT
export const device_by_id = (state, id) => input_of(state).device_by_id(state, id)
export const sync_pointer_cursor = (state, master = null) => input_of(state).sync_pointer_cursor(state, null, master)
export const warp = (state, x, y, master = null) => input_of(state).warp(state, x, y, master)
export const allow_input_events = (state, client, mode, device, master = null) =>
  input_of(state).allow_events(state, client, mode, device, master)
export const keyboard_mods = (state, master = null) => input_of(state).keyboard_mods(state, master)
export const change_pointer_cursor = (state, master, window, cursor, deviceid) => {
  const hook = input_of(state).change_cursor
  if (typeof hook === 'function') return hook(state, master, window, cursor, deviceid)
  const pair = master ?? core_master(state)
  if (pair !== null && pair !== undefined) {
    pair.cursor.xi = { window, cursor, deviceid }
    pair.cursor.resourceId = cursor
  }
  return null
}

export const has_masters = (state) => state.input?.masters instanceof Map

export const pointer_target = (state, deviceid) => {
  if (!has_masters(state)) {
    const device = device_by_id(state, deviceid)
    return device === null || device.type !== 'pointer' ? null : null
  }
  return master_for_pointer(state, deviceid)
}

export const keyboard_target = (state, deviceid) => {
  if (!has_masters(state)) {
    const device = device_by_id(state, deviceid)
    return device === null || device.type !== 'keyboard' ? null : null
  }
  return master_for_keyboard(state, deviceid)
}

export const valid_pointer_target = (state, deviceid) => {
  if (!has_masters(state)) {
    const device = device_by_id(state, deviceid)
    return device !== null && device.type === 'pointer'
  }
  return master_for_pointer(state, deviceid) !== null
}

export const valid_keyboard_target = (state, deviceid) => {
  if (!has_masters(state)) {
    const device = device_by_id(state, deviceid)
    return device !== null && device.type === 'keyboard'
  }
  return master_for_keyboard(state, deviceid) !== null
}
