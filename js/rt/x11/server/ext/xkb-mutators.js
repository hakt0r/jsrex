import { XKB_MAP_COMPONENT } from 'rt:x11/server/protocol/xkb.js'
import { KEYCODE_MAX, KEYCODE_MIN, MODIFIER_NAMES, put_symbols } from 'rt:x11/server/keymap.js'
import { attach_actions } from './xkb-model.js'
import { model_of_state } from './xkb-state.js'
import {
  KEYCODE_COUNT, KEYCODE_FIRST, KEYCODE_LAST, NAMES_ORDER,
  indicator_maps_of, indicator_store, names_for, emit_map_notify, emit_new_keyboard,
  resolve_xkb_master, xkb_device_id,
} from './xkb-wire.js'
import {
  GET_GEOMETRY_FIELDS, SET_COMPAT_FIELDS, SET_DEBUGGING_FIELDS, SET_DEVICE_INFO_FIELDS, SET_GEOMETRY_FIELDS,
  SET_MAP_FIELDS, SET_NAMED_FIELDS, SET_NAMES_FIELDS, align_request, popcount, read_fields,
} from './xkb-codec.js'
import { XKB_ERROR } from 'rt:x11/server/protocol/xkb.js'
import { group_compat_default, indicator_index } from './xkb-indicators.js'

const device_by_id = (state, id) => state.hooks.ext?.input?.device_by_id?.(state, id) ?? null
const bad_keyboard = (ctx, id) => ctx.error((ctx.extension?.firstError ?? 0) + XKB_ERROR.BadKeyboard, id)
const master_for = (state, spec) => {
  const master = resolve_xkb_master(state, spec)
  if (master === null && (state.input?.masters instanceof Map) && spec !== 0 && spec !== 0x100) return undefined
  return master
}
const NEW_KEYBOARD_CHANGED = 0x3
const MOD_BIT = Object.freeze({ shift: 1, lock: 2, control: 4, mod1: 8, mod2: 0x10, mod3: 0x20, mod4: 0x40, mod5: 0x80 })
const keymap_overrides = (state) => state.keymap ?? (state.keymap = new Map())

const sync_modifier_record = (state, model) => {
  state.modifierMap = Object.fromEntries(MODIFIER_NAMES.map((name) => [name, [...(model.modmap?.[name] ?? [])]]))
}

const set_key_modifier = (model, keycode, mods) => {
  for (const name of MODIFIER_NAMES) {
    const codes = (model.modmap[name] ?? []).filter((code) => code !== keycode)
    if ((mods & MOD_BIT[name]) !== 0) codes.push(keycode)
    model.modmap[name] = codes.sort((left, right) => left - right)
  }
}

const expand_virtual_mods = (model, vmods) => {
  let out = 0
  for (let bit = 0; bit < 16; bit++) if ((vmods & (1 << bit)) !== 0) out |= model.vmods?.map?.[bit] ?? 0
  return out & 0xff
}

const parse_types = (request, header, model) => {
  for (let index = 0; index < header.nTypes; index++) {
    const mask = request.u8()
    const realMods = request.u8()
    const vmods = request.u16()
    const levels = request.u8()
    const mapCount = request.u8()
    const preserve = request.u8()
    request.u8()
    const entries = []
    for (let entry = 0; entry < mapCount; entry++) {
      const level = request.u8()
      const entryReal = request.u8()
      const entryVmods = request.u16()
      entries.push({
        active: 1, mask: (entryReal | expand_virtual_mods(model, entryVmods)) & 0xff,
        level, realMods: entryReal, vmods: entryVmods,
      })
    }
    let preserveEntries = null
    if (preserve === 1) {
      preserveEntries = []
      for (let entry = 0; entry < mapCount; entry++) {
        const pMask = request.u8()
        const pReal = request.u8()
        const pVmods = request.u16()
        preserveEntries[entries[entry]?.level ?? entry] = { mask: pMask, realMods: pReal, vmods: pVmods }
      }
    }
    model.types[header.firstType + index] = {
      name: model.types[header.firstType + index]?.name ?? `TYPE_${header.firstType + index}`,
      mask, realMods, vmods, levels, entries, preserve: preserveEntries,
    }
  }
}

const parse_syms = (request, header, model, overrides) => {
  for (let index = 0; index < header.nKeySyms; index++) {
    const kt = [request.u8(), request.u8(), request.u8(), request.u8()]
    const groupInfo = request.u8()
    const width = Math.max(1, request.u8())
    const nSyms = request.u16()
    const count = Math.min(nSyms, 1024)
    const values = []
    for (let sym = 0; sym < count; sym++) values.push(request.u32())
    const keycode = header.firstKeySym + index
    if (keycode < KEYCODE_MIN || keycode > KEYCODE_MAX) continue
    const groupCount = Math.max(1, Math.min(4, groupInfo & 0x0f))
    const groups = []
    for (let group = 0; group < groupCount; group++) {
      groups.push(values.slice(group * width, group * width + width))
    }
    const existing = model.keys.get(keycode)
    const record = {
      code: keycode, kt: kt.slice(0, groupCount), groups, width,
      groupCount, actions: null, mods: existing?.mods ?? 0, vmods: existing?.vmods ?? 0,
      explicit: existing?.explicit ?? 0, repeat: existing?.repeat ?? true,
    }
    model.keys.set(keycode, record)
    put_symbols(overrides, keycode, groups[0] ?? [])
  }
}

const parse_actions = (request, header, model) => {
  const counts = []
  for (let index = 0; index < header.nKeyActs; index++) counts.push(request.u8())
  align_request(request)
  for (let index = 0; index < header.nKeyActs; index++) {
    const keycode = header.firstKeyAct + index
    const count = counts[index]
    const key = model.keys.get(keycode)
    if (key === undefined) {
      request.skip(count * 8)
      continue
    }
    if (count === 0) {
      key.actions = null
      continue
    }
    const actions = []
    for (let action = 0; action < count; action++) actions.push(Uint8Array.from(request.take(8)))
    key.actions = actions
  }
}

const parse_explicit = (request, header, model) => {
  const count = header.totalKeyExplicit !== 0 ? header.totalKeyExplicit : (header.nKeyExplicit === KEYCODE_COUNT ? 0 : header.nKeyExplicit)
  for (let index = 0; index < count; index++) {
    const keycode = request.u8()
    const explicit = request.u8()
    const key = model.keys.get(keycode)
    if (key !== undefined) key.explicit = explicit
  }
  align_request(request)
}

const parse_virtual_mods = (request, header, model) => {
  for (let bit = 0; bit < 16; bit++) {
    if ((header.virtualMods & (1 << bit)) === 0) continue
    const real = request.u8()
    model.vmods.map[bit] = real
  }
  model.vmods.mask |= header.virtualMods
  align_request(request)
}

const parse_modmap = (request, header, model, state) => {
  const count = header.nModMapKeys !== 0 && header.nModMapKeys !== KEYCODE_COUNT
    ? header.nModMapKeys
    : (header.totalModMapKeys !== 0 ? header.totalModMapKeys : header.nModMapKeys)
  for (let index = 0; index < count; index++) {
    const keycode = request.u8()
    const mods = request.u8()
    if (keycode < KEYCODE_MIN || keycode > KEYCODE_MAX) continue
    set_key_modifier(model, keycode, mods)
  }
  align_request(request)
  sync_modifier_record(state, model)
}

const parse_vmodmap = (request, header, model) => {
  const count = header.totalVModMapKeys !== 0
    ? header.totalVModMapKeys
    : (header.nVModMapKeys === KEYCODE_COUNT ? 0 : header.nVModMapKeys)
  model.vmods.keymap = []
  for (let index = 0; index < count; index++) {
    const keycode = request.u8()
    request.u8()
    const vmods = request.u16()
    if (keycode < KEYCODE_MIN || keycode > KEYCODE_MAX) continue
    model.vmods.keymap.push([keycode, vmods])
    const key = model.keys.get(keycode)
    if (key !== undefined) key.vmods = vmods
  }
}

export const set_map = (ctx, request) => {
  const header = read_fields(request, SET_MAP_FIELDS)
  const state = ctx.state
  const model = model_of_state(state)
  const overrides = keymap_overrides(state)
  if ((header.present & XKB_MAP_COMPONENT.KeyTypes) !== 0) parse_types(request, header, model)
  if ((header.present & XKB_MAP_COMPONENT.KeySyms) !== 0) parse_syms(request, header, model, overrides)
  if ((header.present & XKB_MAP_COMPONENT.KeyActions) !== 0) parse_actions(request, header, model)
  if ((header.present & XKB_MAP_COMPONENT.KeyBehaviors) !== 0) request.skip(header.totalKeyBehaviors * 4)
  if ((header.present & XKB_MAP_COMPONENT.VirtualMods) !== 0) parse_virtual_mods(request, header, model)
  if ((header.present & XKB_MAP_COMPONENT.ExplicitComponents) !== 0) parse_explicit(request, header, model)
  if ((header.present & XKB_MAP_COMPONENT.ModifierMap) !== 0) parse_modmap(request, header, model, state)
  if ((header.present & XKB_MAP_COMPONENT.VirtualModMap) !== 0) parse_vmodmap(request, header, model)
  if ((header.present & XKB_MAP_COMPONENT.KeyActions) === 0) attach_actions(model)
  model.width = Math.max(4, ...Array.from(model.keys.values(), (key) => key.width))
  request.rest()
  emit_map_notify(state)
  return null
}

const read_component_names = (request, which) => {
  const names = {}
  NAMES_ORDER.forEach((name, index) => {
    if ((which & (1 << index)) === 0) return
    const length = request.u8()
    names[name] = request.string8(length)
    align_request(request)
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

export const set_compat_map = (ctx, request) => {
  const header = read_fields(request, SET_COMPAT_FIELDS)
  const state = ctx.state
  const model = model_of_state(state)
  let groupCompat = null
  if ((header.groups & 0x0f) !== 0) {
    groupCompat = group_compat_default()
    for (let bit = 0; bit < 4; bit++) {
      if ((header.groups & (1 << bit)) === 0) continue
      groupCompat[bit] = { mask: request.u8(), realMods: request.u8(), vmods: request.u16() }
    }
  }
  const interps = []
  for (let index = 0; index < header.nSI; index++) {
    const sym = request.u32()
    const mods = request.u8()
    const match = request.u8()
    const virtualMod = request.u8()
    const flags = request.u8()
    const action = Uint8Array.from(request.take(8))
    interps.push({ sym, mods, match, virtualMod, flags, action })
  }
  request.rest()
  state.xkbCompat = { ...header, symInterps: header.nSI > 0 ? interps : null, groupCompat }
  if (header.nSI > 0 || header.truncateSI !== 0) {
    if (header.truncateSI !== 0) model.compat = [...interps]
    else model.compat.splice(header.firstSI, header.nSI, ...interps)
    if (header.recomputeActions !== 0) attach_actions(model)
  }
  if (groupCompat !== null) state.xkbCompatGroup = groupCompat
  return null
}

export const set_indicator_map = (ctx, request) => {
  const spec = request.u16()
  request.u16()
  const which = request.u32()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const maps = []
  for (let index = 0; index < popcount(which); index++) maps.push(Uint8Array.from(request.take(12)))
  indicator_store(ctx.state, master).xkbIndicators = { which, maps }
  return null
}

export const set_named_indicator = (ctx, request) => {
  const header = read_fields(request, SET_NAMED_FIELDS)
  request.rest()
  const state = ctx.state
  const master = master_for(state, header.device)
  if (master === undefined) return bad_keyboard(ctx, header.device)
  const index = indicator_index(state, header.indicator, master)
  if (index < 0) return null
  const store = indicator_store(state, master)
  if (header.setState !== 0) {
    const previous = store.xkbIndicatorOverride ?? { mask: 0, value: 0 }
    const bit = 1 << index
    const value = header.on !== 0 ? previous.value | bit : previous.value & ~bit
    store.xkbIndicatorOverride = { mask: previous.mask | bit, value }
  }
  if (header.setMap !== 0) {
    const maps = indicator_maps_of(state, master).map((map) => ({ ...map }))
    maps[index] = {
      ...maps[index],
      flags: header.flags, whichGroups: header.whichGroups, groups: header.groups,
      whichMods: header.whichMods, realMods: header.realMods, vmods: header.virtualMods, ctrls: header.ctrls,
      mods: header.realMods,
    }
    store.xkbIndicatorMaps = maps
  }
  return null
}

export const get_geometry = (ctx, request) => {
  const { device, name } = read_fields(request, GET_GEOMETRY_FIELDS)
  const master = master_for(ctx.state, device)
  if (master === undefined) return bad_keyboard(ctx, device)
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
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
  return ctx.reply(3, (w) => {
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
