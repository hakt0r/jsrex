// XKEYBOARD 1.0 — shared wire constants, map serialisation and notifications.

import { XKB_EVENT, XKB_EVENT_MASK, XKB_MAP_COMPONENT, XKB_STATE } from 'rt:x11/server/protocol/xkb.js'
import { writer } from 'rt:x11/server/protocol/writer.js'
import {
  KEY_TYPES, KEY_TYPE_INDEX, MODIFIER_NAMES, MODIFIER_MASKS,
  xkb_type_for, keycode_range, symbols_for, modifier_map,
} from 'rt:x11/server/keymap.js'

const EMPTY_STATE = Object.freeze({
  mods: 0, baseMods: 0, latchedMods: 0, lockedMods: 0,
  group: 0, lockedGroup: 0, baseGroup: 0, latchedGroup: 0,
  compatState: 0, grabMods: 0, compatGrabMods: 0, lookupMods: 0,
  compatLookupMods: 0, ptrBtnState: 0,
})

const keyboard_state = (state) => state.hooks.ext?.input?.keyboard_state?.(state) ?? EMPTY_STATE

export const DEVICE_ID = 3
export const KEYCODE_FIRST = keycode_range().first
export const KEYCODE_LAST = keycode_range().last
export const KEYCODE_COUNT = keycode_range().count

export const PRESENT = XKB_MAP_COMPONENT.KeyTypes | XKB_MAP_COMPONENT.KeySyms | XKB_MAP_COMPONENT.ModifierMap |
  XKB_MAP_COMPONENT.ExplicitComponents | XKB_MAP_COMPONENT.KeyActions |
  XKB_MAP_COMPONENT.VirtualMods | XKB_MAP_COMPONENT.VirtualModMap

const TYPE_MAP_ENTRIES = Object.freeze({
  ONE_LEVEL: [],
  TWO_LEVEL: [[0x01, 1, 0x01]],
  ALPHABETIC: [[0x01, 1, 0x01], [0x02, 1, 0x02]],
  KEYPAD: [[0x01, 1, 0x01], [0x10, 1, 0x10]],
  FOUR_LEVEL: [[0x01, 1, 0x01], [0x80, 2, 0x80], [0x81, 3, 0x81]],
})

const VIRTUAL_MODS = Object.freeze([
  Object.freeze({ mask: 0x01, real: 0x10 }),
  Object.freeze({ mask: 0x02, real: 0x08 }),
  Object.freeze({ mask: 0x04, real: 0x80 }),
])
export const VIRTUAL_MODS_MASK = 0x07
export const VIRTUAL_MOD_NAMES = Object.freeze(['NumLock', 'Alt', 'LevelThree'])
export const ENABLED_CONTROLS = 0x201

export const NAMES = Object.freeze({ keycodes: 'evdev', geometry: 'pc105', symbols: 'us', physSymbols: 'us', types: 'complete', compat: 'complete' })
const NAMES_MASK = 0x3f
const NAMES_TYPE_BIT = 0x40
const NAMES_LEVEL_BIT = 0x80
const NAMES_KEY_BIT = 0x200
const NAMES_VMOD_BIT = 0x800
export const NAMES_PRESENT = NAMES_MASK | NAMES_TYPE_BIT | NAMES_LEVEL_BIT | NAMES_KEY_BIT | NAMES_VMOD_BIT
export const NAMES_ORDER = ['keycodes', 'geometry', 'symbols', 'physSymbols', 'types', 'compat']

export const names_for = (state) => state.xkbNames ?? NAMES

const map_parts = (state) => ({
  modmap_keys: modifier_keycodes(state),
  vmodmap_keys: virtual_mod_map(),
  syms: key_syms_map(state),
})

export const write_map_body = (w, parts) => {
  write_types(w)
  write_syms(w, parts.syms)
  write_actions_absent(w)
  write_virtual_mods(w)
  write_explicit(w)
  write_modmap(w, parts.modmap_keys)
  write_vmodmap(w, parts.vmodmap_keys)
}

export const write_get_map = (w, state) => {
  const parts = map_parts(state)
  const { modmap_keys, vmodmap_keys, syms } = parts
  write_map_header(w, {
    present: PRESENT,
    firstType: 0,
    nTypes: KEY_TYPES.length,
    firstKeySym: KEYCODE_FIRST,
    totalSyms: syms.total,
    nKeySyms: KEYCODE_COUNT,
    firstKeyExplicit: KEYCODE_FIRST,
    nKeyExplicit: KEYCODE_COUNT,
    totalKeyExplicit: KEYCODE_COUNT,
    firstModMapKey: KEYCODE_FIRST,
    nModMapKeys: KEYCODE_COUNT,
    totalModMapKeys: modmap_keys.length,
    firstVModMapKey: KEYCODE_FIRST,
    nVModMapKeys: KEYCODE_COUNT,
    totalVModMapKeys: vmodmap_keys.length,
    virtualMods: VIRTUAL_MODS_MASK,
  })
  write_map_body(w, parts)
}


const patch8 = (w, offset, value) => {
  const next = w.at(offset + 1)
  w.patch_u16(offset, w.little ? (value & 0xff) | (next << 8) : ((value & 0xff) << 8) | next)
}

const write_map_header = (w, map) => {
  w.length = 40
  w.patch_u16(8, 0); patch8(w, 10, KEYCODE_FIRST); patch8(w, 11, KEYCODE_LAST)
  w.patch_u16(12, map.present); patch8(w, 14, map.firstType); patch8(w, 15, map.nTypes)
  patch8(w, 16, map.nTypes); patch8(w, 17, map.firstKeySym)
  w.patch_u16(18, map.totalSyms); patch8(w, 20, map.nKeySyms); patch8(w, 21, KEYCODE_FIRST)
  w.patch_u16(22, 0); patch8(w, 24, KEYCODE_COUNT); patch8(w, 25, KEYCODE_FIRST)
  patch8(w, 26, 0); patch8(w, 27, 0)
  patch8(w, 28, map.firstKeyExplicit); patch8(w, 29, map.nKeyExplicit); patch8(w, 30, map.totalKeyExplicit)
  patch8(w, 31, map.firstModMapKey); patch8(w, 32, map.nModMapKeys); patch8(w, 33, map.totalModMapKeys)
  patch8(w, 34, map.firstVModMapKey); patch8(w, 35, map.nVModMapKeys); patch8(w, 36, map.totalVModMapKeys)
  patch8(w, 37, 0); w.patch_u16(38, map.virtualMods)
}

// GetMap uses xkbKTMapEntryWireDesc's sibling KTMapEntry, which is 8 bytes:
// active, mods_mask, level, mods_mods, vmods, pad. The 4-byte KTSetMapEntry
// is the SetMap shape; using it here shifts every following type.
const write_types = (w) => {
  for (const type of KEY_TYPES) {
    const entries = TYPE_MAP_ENTRIES[type.name]
    w.u8(type.mask).u8(type.mods).u16(0)
    w.u8(type.levels).u8(entries.length).u8(0).u8(0)
    for (const [mask, level, mods] of entries) w.u8(1).u8(mask).u8(level).u8(mods).u16(0).u16(0)
  }
}

const key_syms_map = (state) => {
  const codes = []
  let total = 0
  for (let code = KEYCODE_FIRST; code <= KEYCODE_LAST; code++) {
    const type = xkb_type_for(code, state.keymap)
    const levels = KEY_TYPES[KEY_TYPE_INDEX[type]].levels
    codes.push({ code, index: KEY_TYPE_INDEX[type], levels })
    total += levels
  }
  return { codes, total, overrides: state.keymap }
}

// Each xkbSymMapWireDesc is followed immediately by that key's keysym list
// (xkbproto GetMap), not by the next descriptor.
const write_syms = (w, syms) => {
  for (const entry of syms.codes) {
    w.u8(entry.index).u8(0).u8(0).u8(0)
    w.u8(1).u8(entry.levels).u16(entry.levels)
    const values = symbols_for(entry.code, syms.overrides)
    for (let level = 0; level < entry.levels; level++) w.u32(values[level] ?? 0)
  }
}

const write_actions_absent = (w) => {
  for (let code = 0; code < KEYCODE_COUNT; code++) w.u8(0)
  w.align()
}

const write_virtual_mods = (w) => {
  for (const mod of VIRTUAL_MODS) w.u8(mod.real)
  w.align()
}

const write_explicit = (w) => {
  for (let code = KEYCODE_FIRST; code <= KEYCODE_LAST; code++) w.u8(code).u8(0)
}

const modifier_keycodes = (state) => {
  const map = modifier_map(state.modifierMap)
  const entries = []
  for (const name of MODIFIER_NAMES) {
    for (const code of map[name]) entries.push([code, MODIFIER_MASKS[name]])
  }
  return entries.sort((left, right) => left[0] - right[0])
}

const virtual_mod_map = () => {
  const entries = [[64, 0x02], [77, 0x01], [78, 0x04], [108, 0x02]]
  return entries.sort((left, right) => left[0] - right[0])
}

const write_modmap = (w, entries) => {
  for (const [code, mask] of entries) w.u8(code).u8(mask)
  w.align()
}

const write_vmodmap = (w, entries) => {
  for (const [code, vmods] of entries) w.u8(code).u8(0).u16(vmods)
}

export const install_hooks = (state) => {
  state.xkbNotifyState = (target, changed, keycode) => emit_state_notify(target, changed, keycode)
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

export const emit_state_notify = (state, changed = XKB_STATE.ModifierState, keycode = 0) => {
  emit_to(state, XKB_EVENT_MASK.StateNotify, (client, firstEvent) => {
    const current = keyboard_state(state)
    const w = writer({ little: client.little, size: 32 })
    w.u8(firstEvent).u8(XKB_EVENT.StateNotify).u16(client.sequence & 0xffff)
    w.u32(state.time).u8(DEVICE_ID)
    w.u8(current.mods).u8(current.baseMods).u8(current.latchedMods).u8(current.lockedMods)
    w.u8(current.group).i16(current.baseGroup).i16(current.latchedGroup).u8(current.lockedGroup)
    w.u8(current.compatState).u8(current.grabMods).u8(current.compatGrabMods)
    w.u8(current.lookupMods).u8(current.compatLookupMods)
    w.u16(current.ptrBtnState).u16(changed & 0xffff)
    w.u8(keycode).u8(0).u8(0).u8(0)
    return w.finish()
  })
}

export const emit_controls_notify = (state, changed) => {
  emit_to(state, XKB_EVENT_MASK.ControlsNotify, (client, firstEvent) => {
    const w = writer({ little: client.little, size: 32 })
    w.u8(firstEvent).u8(XKB_EVENT.ControlsNotify).u16(client.sequence & 0xffff)
    w.u32(state.time).u8(DEVICE_ID).u8(4).u16(0)
    w.u32(changed).u32(ENABLED_CONTROLS).u32(0)
    w.u8(0).u8(0).u8(0).u8(0).u32(0)
    return w.finish()
  })
}

export const emit_new_keyboard = (state, changed) => {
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
  emit_to(state, XKB_EVENT_MASK.MapNotify, (client, firstEvent) => {
    const w = writer({ little: client.little, size: 32 })
    w.u8(firstEvent).u8(XKB_EVENT.MapNotify).u16(client.sequence & 0xffff)
    w.u32(state.time).u8(DEVICE_ID).u8(0).u16(PRESENT)
    w.u8(KEYCODE_FIRST).u8(KEYCODE_LAST).u8(0).u8(KEY_TYPES.length)
    w.u8(KEYCODE_FIRST).u8(KEYCODE_COUNT).u8(KEYCODE_FIRST).u8(0)
    w.u8(KEYCODE_FIRST).u8(0).u8(KEYCODE_FIRST).u8(KEYCODE_COUNT)
    w.u8(KEYCODE_FIRST).u8(11).u8(KEYCODE_FIRST).u8(4)
    w.u16(VIRTUAL_MODS_MASK).u16(0)
    return w.finish()
  })
}
