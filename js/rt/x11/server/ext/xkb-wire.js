import { XKB_EVENT, XKB_EVENT_MASK, XKB_STATE } from 'rt:x11/server/protocol/xkb.js'
import { writer } from 'rt:x11/server/protocol/writer.js'
import { model_of_state, snapshot_of_state, session_of_state } from './xkb-state.js'
import {
  KEYCODE_COUNT, KEYCODE_FIRST, KEYCODE_LAST, PRESENT,
} from './xkb-map-wire.js'
import { core_master, is_core_master, keyboard_of, master_for_keyboard, master_keyboard_id, resolve_master } from '../input/masters.js'

export {
  KEYCODE_COUNT, KEYCODE_FIRST, KEYCODE_LAST, PRESENT, write_get_map, write_map_body,
} from './xkb-map-wire.js'

const EMPTY_STATE = Object.freeze({
  mods: 0, baseMods: 0, latchedMods: 0, lockedMods: 0,
  group: 0, lockedGroup: 0, baseGroup: 0, latchedGroup: 0,
  compatState: 0, grabMods: 0, compatGrabMods: 0, lookupMods: 0,
  compatLookupMods: 0, ptrBtnState: 0,
})

const keyboard_state = (state, master = null) => state.hooks.ext?.input?.keyboard_state?.(state, master) ?? EMPTY_STATE

export const DEVICE_ID = 3

export const resolve_xkb_master = (state, deviceSpec) => {
  if (deviceSpec === 0 || deviceSpec === 0x100) return core_master(state)
  if (!(state.input?.masters instanceof Map)) return null
  return master_for_keyboard(state, deviceSpec)
}

export const xkb_device_id = (state, master = null) => master_keyboard_id(state, master)

export const indicator_store = (state, master = null) => {
  if (!(state.input?.masters instanceof Map)) return state
  const pair = master === null || master === undefined ? core_master(state) : resolve_master(state, master)
  if (pair === null || pair === undefined || is_core_master(state, pair)) return state
  return keyboard_of(state, pair) ?? state.input?.keyboard ?? state
}

export const read_get_map_request = (request) => ({
  deviceSpec: request.u16(),
  full: request.u16(),
  partial: request.u16(),
  firstType: request.u8(),
  nTypes: request.u8(),
  firstKeySym: request.u8(),
  nKeySyms: request.u8(),
  firstKeyAct: request.u8(),
  nKeyActs: request.u8(),
  firstKeyBehavior: request.u8(),
  nKeyBehaviors: request.u8(),
  virtualMods: request.u16(),
  firstKeyExplicit: request.u8(),
  nKeyExplicit: request.u8(),
  firstModMapKey: request.u8(),
  nModMapKeys: request.u8(),
  firstVModMapKey: request.u8(),
  nVModMapKeys: request.u8(),
})

export const ENABLED_CONTROLS = 0x201
const REPEAT_MASK = 0x01

export const NAMES = Object.freeze({
  keycodes: 'evdev', geometry: 'pc105', symbols: 'us', physSymbols: 'us', types: 'complete', compat: 'complete',
})
export const NAMES_ORDER = ['keycodes', 'geometry', 'symbols', 'physSymbols', 'types', 'compat']
export const NAMES_PRESENT = 0x3f | 0x40 | 0x80 | 0x200 | 0x800
export const VIRTUAL_MODS_MASK = 0xff
export const VIRTUAL_MOD_NAMES = Object.freeze(['NumLock', 'Alt', 'LevelThree', 'Super', 'LevelFive', 'Meta', 'Hyper', 'ScrollLock'])

export const model_names = (state) => {
  const model = model_of_state(state)
  return {
    keycodes: model.rules || 'evdev',
    geometry: model.model || 'pc105',
    symbols: model.layout || 'us',
    physSymbols: model.layout || 'us',
    types: 'complete',
    compat: 'complete',
  }
}

export const names_for = (state) => ({ ...model_names(state), ...(state.xkbNames ?? {}) })


export const install_hooks = (state) => {
  state.xkbNotifyState = (target, changed, keycode, master) => emit_state_notify(target, changed, keycode, master)
}

export const emit_to = (state, bit, build) => {
  const entry = state.byName?.get('XKEYBOARD')
  if (entry === undefined) return
  for (const client of state.clients) {
    if (client.closed) continue
    const selection = state.xkbSelections?.get(client.id)
    if (selection === undefined || (selection.events & bit) === 0) continue
    client.out.push(build(client, entry.firstEvent))
  }
}

export const emit_state_notify = (state, changed = XKB_STATE.ModifierState, keycode = 0, master = null) => {
  emit_to(state, XKB_EVENT_MASK.StateNotify, (client, firstEvent) => {
    const current = keyboard_state(state, master)
    const w = writer({ little: client.little, size: 32 })
    w.u8(firstEvent).u8(XKB_EVENT.StateNotify).u16(client.sequence & 0xffff)
    w.u32(state.time).u8(xkb_device_id(state, master))
    w.u8(current.mods).u8(current.baseMods).u8(current.latchedMods).u8(current.lockedMods)
    w.u8(current.group).i16(current.baseGroup).i16(current.latchedGroup).u8(current.lockedGroup)
    w.u8(current.compatState).u8(current.grabMods).u8(current.compatGrabMods)
    w.u8(current.lookupMods).u8(current.compatLookupMods)
    w.u16(current.ptrBtnState).u16(changed & 0xffff)
    w.u8(keycode).u8(0).u8(0).u8(0)
    return w.finish()
  })
}

export const emit_controls_notify = (state, changed, master = null) => {
  emit_to(state, XKB_EVENT_MASK.ControlsNotify, (client, firstEvent) => {
    const keyboard = keyboard_of(state, master) ?? state.input.keyboard
    const enabled = keyboard.repeatEnabled ? ENABLED_CONTROLS : ENABLED_CONTROLS & ~REPEAT_MASK
    const w = writer({ little: client.little, size: 32 })
    w.u8(firstEvent).u8(XKB_EVENT.ControlsNotify).u16(client.sequence & 0xffff)
    w.u32(state.time).u8(xkb_device_id(state, master)).u8(4).u16(0)
    w.u32(changed).u32(enabled).u32(changed & enabled)
    w.u8(0).u8(0).u8(0).u8(0).u32(0)
    return w.finish()
  })
}

const noop = () => {}

const refresh_wayland_keymap = (state) => {
  if (typeof state.waylandKeymapRefresh !== 'function') return
  Promise.resolve(state.waylandKeymapRefresh()).catch(noop)
}

export const emit_new_keyboard = (state, changed) => {
  refresh_wayland_keymap(state)
  emit_to(state, XKB_EVENT_MASK.NewKeyboardNotify, (client, firstEvent) => {
    const w = writer({ little: client.little, size: 32 })
    w.u8(firstEvent).u8(XKB_EVENT.NewKeyboardNotify).u16(client.sequence & 0xffff)
    w.u32(state.time).u8(DEVICE_ID).u8(DEVICE_ID)
    w.u8(KEYCODE_FIRST).u8(KEYCODE_LAST).u8(KEYCODE_FIRST).u8(KEYCODE_LAST)
    w.u8(1).u8(0).u16(changed).u8(0).u8(0)
    w.u32(0).u32(0).u32(0)
    return w.finish()
  })
}

export const emit_map_notify = (state) => {
  refresh_wayland_keymap(state)
  const model = model_of_state(state)
  const types = model.types.length
  emit_to(state, XKB_EVENT_MASK.MapNotify, (client, firstEvent) => {
    const w = writer({ little: client.little, size: 32 })
    w.u8(firstEvent).u8(XKB_EVENT.MapNotify).u16(client.sequence & 0xffff)
    w.u32(state.time).u8(DEVICE_ID).u8(0).u16(PRESENT)
    w.u8(KEYCODE_FIRST).u8(KEYCODE_LAST).u8(0).u8(types)
    w.u8(KEYCODE_FIRST).u8(KEYCODE_COUNT).u8(KEYCODE_FIRST).u8(KEYCODE_COUNT)
    w.u8(KEYCODE_FIRST).u8(KEYCODE_COUNT).u8(KEYCODE_FIRST).u8(0)
    w.u8(KEYCODE_FIRST).u8(KEYCODE_COUNT).u8(KEYCODE_FIRST).u8((model.vmods?.mask ?? 0) & 0xff)
    w.u16(model.vmods?.mask ?? 0).u16(0)
    return w.finish()
  })
}

export const indicator_maps_of = (state, master = null) => {
  const model = model_of_state(state)
  const store = indicator_store(state, master)
  if (store.xkbIndicatorMaps !== undefined) return store.xkbIndicatorMaps
  return model.indicators ?? []
}

export const snapshot_for = (state, master = null) => {
  const session = session_of_state(state, master)
  if (session?.snapshot !== undefined) return session.snapshot()
  const hook = keyboard_state(state, master)
  return snapshot_of_state({
    baseMods: hook.baseMods, latchedMods: hook.latchedMods, lockedMods: hook.lockedMods,
    baseGroup: hook.baseGroup, latchedGroup: hook.latchedGroup, lockedGroup: hook.lockedGroup,
    effectiveGroup: hook.group,
  })
}
