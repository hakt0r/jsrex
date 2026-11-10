// XKEYBOARD 1.0 — write-side handlers and their wire readers.

import { XKB_MAP_COMPONENT } from 'rt:x11/server/protocol/xkb.js'
import { put_symbols, put_modifier } from 'rt:x11/server/keymap.js'
import {
  DEVICE_ID, KEYCODE_FIRST, KEYCODE_LAST, NAMES_ORDER,
  names_for, emit_map_notify, emit_new_keyboard,
} from './xkb-wire.js'

const device_by_id = (state, id) => state.hooks.ext?.input?.device_by_id?.(state, id) ?? null

const NEW_KEYBOARD_CHANGED = 0x3

const SET_MAP_FIELDS = [
  ['device', 'u16'], ['present', 'u16'], ['flags', 'u16'],
  ['min', 'u8'], ['max', 'u8'], ['firstType', 'u8'], ['nTypes', 'u8'],
  ['firstKeySym', 'u8'], ['nKeySyms', 'u8'], ['totalSyms', 'u16'],
  ['firstKeyAct', 'u8'], ['nKeyActs', 'u8'], ['totalActs', 'u16'],
  ['firstKeyBehavior', 'u8'], ['nKeyBehaviors', 'u8'], ['totalKeyBehaviors', 'u8'],
  ['firstKeyExplicit', 'u8'], ['nKeyExplicit', 'u8'], ['totalKeyExplicit', 'u8'],
  ['firstModMapKey', 'u8'], ['nModMapKeys', 'u8'], ['totalModMapKeys', 'u8'],
  ['firstVModMapKey', 'u8'], ['nVModMapKeys', 'u8'], ['totalVModMapKeys', 'u8'],
  ['virtualMods', 'u16'],
]
const SET_COMPAT_FIELDS = [
  ['device', 'u16'], ['pad', 'u8'], ['recomputeActions', 'u8'], ['truncateSI', 'u8'],
  ['groups', 'u8'], ['firstSI', 'u16'], ['nSI', 'u16'], ['pad2', 'u16'],
]
const SET_NAMES_FIELDS = [
  ['device', 'u16'], ['virtualMods', 'u16'], ['which', 'u32'],
  ['firstType', 'u8'], ['nTypes', 'u8'], ['firstKTLevel', 'u8'], ['nKTLevels', 'u8'],
  ['indicators', 'u32'], ['groupNames', 'u8'], ['nRadioGroups', 'u8'],
  ['firstKey', 'u8'], ['nKeys', 'u8'], ['nKeyAliases', 'u8'], ['pad', 'u8'],
  ['totalKTLevelNames', 'u16'],
]
const GET_GEOMETRY_FIELDS = [['device', 'u16'], ['pad', 'u16'], ['name', 'u32']]
const SET_GEOMETRY_FIELDS = [
  ['device', 'u16'], ['nShapes', 'u8'], ['nSections', 'u8'], ['name', 'u32'],
  ['widthMM', 'u16'], ['heightMM', 'u16'], ['nProperties', 'u16'], ['nColors', 'u16'],
  ['nDoodads', 'u16'], ['nKeyAliases', 'u16'], ['baseColor', 'u8'], ['labelColor', 'u8'],
  ['pad', 'u16'],
]
const SET_DEVICE_INFO_FIELDS = [
  ['device', 'u16'], ['firstBtn', 'u8'], ['nBtns', 'u8'], ['change', 'u16'], ['nDeviceLedFBs', 'u16'],
]
const SET_DEBUGGING_FIELDS = [
  ['msgLength', 'u16'], ['pad', 'u16'], ['affectFlags', 'u32'], ['flags', 'u32'],
  ['affectCtrls', 'u32'], ['ctrls', 'u32'],
]

const read_fields = (request, schema) =>
  Object.fromEntries(schema.map(([name, kind]) => [name, request[kind]()]))

const popcount = (value) => {
  let count = 0
  for (let bits = value; bits !== 0; bits &= bits - 1) count++
  return count
}

const keymap_overrides = (state) => state.keymap ?? (state.keymap = new Map())

export const set_map = (ctx, request) => {
  const header = read_fields(request, SET_MAP_FIELDS)
  apply_set_map(ctx.state, header, request)
  request.rest()
  emit_map_notify(ctx.state)
  return null
}

const apply_set_map = (state, header, request) => {
  const overrides = keymap_overrides(state)
  if (header.present & XKB_MAP_COMPONENT.KeyTypes) skip_types(request, header.nTypes)
  if (header.present & XKB_MAP_COMPONENT.KeySyms) read_key_syms(request, header, overrides)
  if (header.present & XKB_MAP_COMPONENT.KeyActions) skip_actions(request, header)
  if (header.present & XKB_MAP_COMPONENT.KeyBehaviors) request.skip(header.totalKeyBehaviors * 4)
  if (header.present & XKB_MAP_COMPONENT.VirtualMods) skip_virtual_mods(request, header.virtualMods)
  if (header.present & XKB_MAP_COMPONENT.ExplicitComponents) request.skip(header.totalKeyExplicit * 2)
  if (header.present & XKB_MAP_COMPONENT.ModifierMap) apply_mod_map(state, request, header)
  if (header.present & XKB_MAP_COMPONENT.VirtualModMap) request.skip(header.totalVModMapKeys * 4)
}

const skip_types = (request, count) => {
  for (let i = 0; i < count; i++) {
    request.skip(4)
    request.u8()
    const entries = request.u8()
    const preserve = request.u8()
    request.u8()
    request.skip(entries * 4 + (preserve === 1 ? entries * 4 : 0))
  }
}

const read_key_syms = (request, header, overrides) => {
  for (let i = 0; i < header.nKeySyms; i++) {
    request.skip(4)
    request.u8()
    request.u8()
    const count = request.u16()
    const values = []
    for (let level = 0; level < count; level++) values.push(request.u32())
    const keycode = header.firstKeySym + i
    if (keycode >= KEYCODE_FIRST && keycode <= KEYCODE_LAST) put_symbols(overrides, keycode, values)
  }
}

const skip_actions = (request, header) => {
  request.skip(header.nKeyActs)
  request.align()
  request.skip(header.totalActs * 8)
}

const skip_virtual_mods = (request, virtualMods) => {
  request.skip(popcount(virtualMods))
  request.align()
}

const apply_mod_map = (state, request, header) => {
  for (let i = 0; i < header.totalModMapKeys; i++) {
    const keycode = request.u8()
    const mods = request.u8()
    if (keycode < KEYCODE_FIRST || keycode > KEYCODE_LAST) continue
    state.modifierMap = put_modifier(state.modifierMap, keycode, mods)
  }
}

const read_component_names = (request, which) => {
  const names = {}
  NAMES_ORDER.forEach((name, index) => {
    if ((which & (1 << index)) === 0) return
    const length = request.u8()
    names[name] = request.string8(length)
    request.align()
  })
  return names
}

export const set_names = (ctx, request) => {
  const header = read_fields(request, SET_NAMES_FIELDS)
  const names = { ...names_for(ctx.state), ...read_component_names(request, header.which) }
  ctx.state.xkbNames = names
  request.rest()
  emit_new_keyboard(ctx.state, NEW_KEYBOARD_CHANGED)
  return null
}

export const get_indicator_map = (ctx, request) => {
  request.rest()
  return ctx.reply(DEVICE_ID, (w) => {
    w.length = 8
    w.u32(0).u32(0).u8(0).pad(15)
  })
}

export const set_indicator_map = (ctx, request) => {
  request.u16()
  request.u16()
  const which = request.u32()
  const maps = []
  for (let i = 0; i < popcount(which); i++) maps.push(request.take(12))
  ctx.state.xkbIndicators = { which, maps }
  return null
}

export const get_compat_map = (ctx, request) => {
  request.rest()
  return ctx.reply(DEVICE_ID, (w) => {
    w.length = 8
    w.u8(0x0f).u8(0).u16(0).u16(1).u16(1).pad(16)
    w.u32(0).u8(0).u8(0).u8(0).u8(0xff).pad(8)
    for (let group = 0; group < 4; group++) w.u8(0).u8(0).u16(0)
  })
}

export const set_compat_map = (ctx, request) => {
  ctx.state.xkbCompat = read_fields(request, SET_COMPAT_FIELDS)
  request.rest()
  return null
}

export const get_geometry = (ctx, request) => {
  const { name } = read_fields(request, GET_GEOMETRY_FIELDS)
  return ctx.reply(DEVICE_ID, (w) => {
    w.length = 8
    w.u32(name).u8(0).u8(0)
    w.u16(0).u16(0).u16(0).u16(0).u16(0).u16(0).u16(0).u16(0)
    w.u8(0).u8(0)
  })
}

export const set_geometry = (ctx, request) => {
  ctx.state.xkbGeometry = read_fields(request, SET_GEOMETRY_FIELDS)
  request.rest()
  emit_new_keyboard(ctx.state, NEW_KEYBOARD_CHANGED)
  return null
}

export const get_kbd_by_name = (ctx, request) => {
  request.rest()
  return ctx.reply(DEVICE_ID, (w) => {
    w.length = 8
    w.u8(KEYCODE_FIRST).u8(KEYCODE_LAST).u8(0).u8(0)
    w.u16(0).u16(0)
    w.u32(0).u32(0).u32(0).u32(0)
  })
}

export const set_device_info = (ctx, request) => {
  const info = read_fields(request, SET_DEVICE_INFO_FIELDS)
  const device = device_by_id(ctx.state, info.device & 0xff)
  if (device !== undefined) {
    device.firstBtn = info.firstBtn
    device.nBtns = info.nBtns
  }
  ctx.state.xkbDeviceInfo = info
  request.rest()
  return null
}

export const set_debugging_flags = (ctx, request) => {
  const debug = read_fields(request, SET_DEBUGGING_FIELDS)
  ctx.state.xkbDebug = { flags: debug.flags, ctrls: debug.ctrls }
  request.rest()
  return ctx.reply(0, (w) => {
    w.length = 8
    w.u32(debug.flags).u32(debug.ctrls).u32(debug.flags).u32(debug.ctrls).u32(0).u32(0)
  })
}
