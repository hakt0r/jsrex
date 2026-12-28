import { XKB_EVENT, XKB_EVENT_MASK, XKB_MAP_COMPONENT, XKB_STATE } from 'rt:x11/server/protocol/xkb.js'
import { writer } from 'rt:x11/server/protocol/writer.js'
import { key_name, keycode_range } from 'rt:x11/server/keymap.js'
import { model_of_state, snapshot_of_state, session_of_state } from './xkb-state.js'
import { core_master, is_core_master, keyboard_of, master_for_keyboard, master_keyboard_id, resolve_master } from '../input/masters.js'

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
export const KEYCODE_FIRST = keycode_range().first
export const KEYCODE_LAST = keycode_range().last
export const KEYCODE_COUNT = keycode_range().count

export const PRESENT = XKB_MAP_COMPONENT.KeyTypes | XKB_MAP_COMPONENT.KeySyms | XKB_MAP_COMPONENT.ModifierMap |
  XKB_MAP_COMPONENT.ExplicitComponents | XKB_MAP_COMPONENT.KeyActions |
  XKB_MAP_COMPONENT.VirtualMods | XKB_MAP_COMPONENT.VirtualModMap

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

const patch8 = (w, offset, value) => {
  const next = w.at(offset + 1)
  w.patch_u16(offset, w.little ? (value & 0xff) | (next << 8) : ((value & 0xff) << 8) | next)
}

const key_actions_count = (key) => (key.actions === null || key.actions === undefined ? 0 : key.width * key.groupCount)

const modmap_entries = (model) => {
  const by_key = new Map()
  for (const name of Object.keys(model.modmap ?? {})) {
    const bit = { shift: 1, lock: 2, control: 4, mod1: 8, mod2: 0x10, mod3: 0x20, mod4: 0x40, mod5: 0x80 }[name]
    for (const code of model.modmap[name] ?? []) by_key.set(code, (by_key.get(code) ?? 0) | bit)
  }
  return [...by_key.entries()].sort((left, right) => left[0] - right[0])
}

const vmodmap_entries = (model) => {
  const entries = model.vmods?.keymap ?? []
  return entries.filter(([, vmods]) => vmods !== 0).sort((left, right) => left[0] - right[0])
}

const explicit_entries = (model) => {
  const entries = []
  for (let code = KEYCODE_FIRST; code <= KEYCODE_LAST; code++) {
    const explicit = model.keys.get(code)?.explicit ?? 0
    if (explicit !== 0) entries.push([code, explicit])
  }
  return entries
}

const total_syms = (model, first = KEYCODE_FIRST, count = KEYCODE_COUNT) => {
  let total = 0
  for (let offset = 0; offset < count; offset++) {
    const key = model.keys.get(first + offset)
    if (key !== undefined) total += key.width * key.groupCount
  }
  return total
}

const total_actions = (model, first = KEYCODE_FIRST, count = KEYCODE_COUNT) => {
  let total = 0
  for (let offset = 0; offset < count; offset++) {
    const key = model.keys.get(first + offset)
    if (key !== undefined) total += key_actions_count(key)
  }
  return total
}

const write_types = (w, types) => {
  for (const type of types) {
    w.u8(type.mask & 0xff).u8(type.realMods & 0xff).u16(type.vmods & 0xffff)
    w.u8(type.levels).u8(type.entries.length).u8(type.preserve ? 1 : 0).u8(0)
    for (const entry of type.entries) {
      w.u8(entry.active ? 1 : 0).u8(entry.mask & 0xff).u8(entry.level).u8(entry.realMods & 0xff)
      w.u16(entry.vmods & 0xffff).u16(0)
    }
    if (type.preserve) {
      for (const entry of type.entries) {
        const preserve = type.preserve[entry.level] ?? {}
        w.u8(preserve.mask ?? 0).u8(preserve.realMods ?? 0).u16(preserve.vmods ?? 0)
      }
    }
  }
}

const write_syms = (w, model, first, count) => {
  for (let offset = 0; offset < count; offset++) {
    const code = first + offset
    const key = model.keys.get(code)
    const groups = key?.groupCount ?? 1
    const width = key?.width ?? 1
    const kt = [0, 0, 0, 0]
    for (let group = 0; group < Math.min(groups, 4); group++) kt[group] = key?.kt?.[group] ?? 0
    w.u8(kt[0]).u8(kt[1]).u8(kt[2]).u8(kt[3])
    w.u8(groups & 0x0f).u8(width).u16(width * groups)
    for (let group = 0; group < groups; group++) {
      const syms = key?.groups?.[group] ?? []
      for (let level = 0; level < width; level++) w.u32(syms[level] ?? 0)
    }
  }
}

const write_actions = (w, model, first, count) => {
  for (let offset = 0; offset < count; offset++) {
    const key = model.keys.get(first + offset)
    w.u8(key === undefined ? 0 : key_actions_count(key))
  }
  w.align()
  for (let offset = 0; offset < count; offset++) {
    const key = model.keys.get(first + offset)
    if (key === undefined || key.actions === null || key.actions === undefined) continue
    for (const action of key.actions) w.bytes(action)
  }
}

const write_virtual_mods = (w, model, mask) => {
  for (let bit = 0; bit < 16; bit++) if ((mask & (1 << bit)) !== 0) w.u8(model.vmods.map?.[bit] ?? 0)
  w.align()
}

const write_explicit = (w, entries) => {
  for (const [code, explicit] of entries) w.u8(code).u8(explicit)
  w.align()
}

const write_modmap = (w, entries) => {
  for (const [code, mods] of entries) w.u8(code).u8(mods)
  w.align()
}

const write_vmodmap = (w, entries) => {
  for (const [code, vmods] of entries) w.u8(code).u8(0).u16(vmods)
}

const map_parts = (state) => {
  const model = model_of_state(state)
  const modmap = modmap_entries(model)
  const vmodmap = vmodmap_entries(model)
  const explicit = explicit_entries(model)
  const totalSyms = total_syms(model)
  const totalActs = total_actions(model)
  return { model, modmap, vmodmap, explicit, totalSyms, totalActs, types: model.types }
}

const keycode_range_of = (request, component, first, count) => {
  if ((request.full & component) !== 0) return { present: true, first: KEYCODE_FIRST, count: KEYCODE_COUNT }
  if ((request.partial & component) === 0) return { present: false, first: 0, count: 0 }
  const start = Math.max(KEYCODE_FIRST, Math.min(KEYCODE_LAST, first))
  const available = KEYCODE_LAST - start + 1
  const selected = Math.min(count, available)
  return { present: selected > 0, first: selected > 0 ? start : 0, count: selected }
}

const type_range_of = (request, total) => {
  if ((request.full & XKB_MAP_COMPONENT.KeyTypes) !== 0) return { present: true, first: 0, count: total }
  if ((request.partial & XKB_MAP_COMPONENT.KeyTypes) === 0) return { present: false, first: 0, count: 0 }
  const start = Math.max(0, Math.min(total, request.firstType))
  const selected = Math.min(request.nTypes, total - start)
  return { present: selected > 0, first: selected > 0 ? start : 0, count: selected }
}

const entry_range_of = (request, component, entries, first, count) => {
  if ((request.full & component) !== 0) {
    return { present: true, first: KEYCODE_FIRST, count: KEYCODE_COUNT, entries }
  }
  if ((request.partial & component) === 0) return { present: false, first: 0, count: 0, entries: [] }
  const start = Math.max(KEYCODE_FIRST, Math.min(KEYCODE_LAST, first))
  const available = KEYCODE_LAST - start + 1
  const selected = Math.min(count, available)
  const end = start + selected
  return {
    present: selected > 0,
    first: selected > 0 ? start : 0,
    count: selected,
    entries: entries.filter(([code]) => code >= start && code < end),
  }
}

const vmods_of = (request, model) => {
  if ((request.full & XKB_MAP_COMPONENT.VirtualMods) !== 0) return { present: true, mask: model.vmods?.mask ?? 0 }
  if ((request.partial & XKB_MAP_COMPONENT.VirtualMods) === 0) return { present: false, mask: 0 }
  return { present: true, mask: (model.vmods?.mask ?? 0) & request.virtualMods }
}

const select_map = (parts, request) => {
  const { model } = parts
  const types = type_range_of(request, parts.types.length)
  const syms = keycode_range_of(request, XKB_MAP_COMPONENT.KeySyms, request.firstKeySym, request.nKeySyms)
  const actions = keycode_range_of(request, XKB_MAP_COMPONENT.KeyActions, request.firstKeyAct, request.nKeyActs)
  const explicit = entry_range_of(request, XKB_MAP_COMPONENT.ExplicitComponents, parts.explicit,
    request.firstKeyExplicit, request.nKeyExplicit)
  const modmap = entry_range_of(request, XKB_MAP_COMPONENT.ModifierMap, parts.modmap,
    request.firstModMapKey, request.nModMapKeys)
  const vmodmap = entry_range_of(request, XKB_MAP_COMPONENT.VirtualModMap, parts.vmodmap,
    request.firstVModMapKey, request.nVModMapKeys)
  const vmods = vmods_of(request, model)
  const present = (request.full | request.partial) & PRESENT
  return { present, types, syms, actions, explicit, modmap, vmodmap, vmods }
}

export const write_map_body = (w, parts, selection) => {
  if (selection.types.present) write_types(w, parts.types.slice(selection.types.first, selection.types.first + selection.types.count))
  if (selection.syms.present) write_syms(w, parts.model, selection.syms.first, selection.syms.count)
  if (selection.actions.present) write_actions(w, parts.model, selection.actions.first, selection.actions.count)
  if (selection.vmods.present) write_virtual_mods(w, parts.model, selection.vmods.mask)
  if (selection.explicit.present) write_explicit(w, selection.explicit.entries)
  if (selection.modmap.present) write_modmap(w, selection.modmap.entries)
  if (selection.vmodmap.present) write_vmodmap(w, selection.vmodmap.entries)
}

export const write_get_map = (w, state, request = { full: PRESENT, partial: 0 }) => {
  const parts = map_parts(state)
  const selection = select_map(parts, request)
  const map = {
    present: selection.present,
    firstType: selection.types.first,
    nTypes: selection.types.count,
    totalTypes: selection.types.count,
    firstKeySym: selection.syms.first,
    totalSyms: selection.syms.present ? total_syms(parts.model, selection.syms.first, selection.syms.count) : 0,
    nKeySyms: selection.syms.count,
    firstKeyAct: selection.actions.first,
    totalActs: selection.actions.present ? total_actions(parts.model, selection.actions.first, selection.actions.count) : 0,
    nKeyActs: selection.actions.count,
    firstKeyBehavior: 0,
    nKeyBehaviors: 0,
    totalKeyBehaviors: 0,
    firstKeyExplicit: selection.explicit.first,
    nKeyExplicit: selection.explicit.count,
    totalKeyExplicit: selection.explicit.entries.length,
    firstModMapKey: selection.modmap.first,
    nModMapKeys: selection.modmap.count,
    totalModMapKeys: selection.modmap.entries.length,
    firstVModMapKey: selection.vmodmap.first,
    nVModMapKeys: selection.vmodmap.count,
    totalVModMapKeys: selection.vmodmap.entries.length,
    virtualMods: selection.vmods.mask,
  }
  write_map_header(w, map)
  write_map_body(w, parts, selection)
}

const write_map_header = (w, map) => {
  w.length = 40
  w.patch_u16(8, 0)
  patch8(w, 10, KEYCODE_FIRST)
  patch8(w, 11, KEYCODE_LAST)
  w.patch_u16(12, map.present)
  patch8(w, 14, map.firstType)
  patch8(w, 15, map.nTypes)
  patch8(w, 16, map.totalTypes)
  patch8(w, 17, map.firstKeySym & 0xff)
  w.patch_u16(18, map.totalSyms)
  patch8(w, 20, map.nKeySyms & 0xff)
  patch8(w, 21, map.firstKeyAct & 0xff)
  w.patch_u16(22, map.totalActs)
  patch8(w, 24, map.nKeyActs & 0xff)
  patch8(w, 25, map.firstKeyBehavior & 0xff)
  patch8(w, 26, map.nKeyBehaviors & 0xff)
  patch8(w, 27, map.totalKeyBehaviors & 0xff)
  patch8(w, 28, map.firstKeyExplicit & 0xff)
  patch8(w, 29, map.nKeyExplicit & 0xff)
  patch8(w, 30, map.totalKeyExplicit & 0xff)
  patch8(w, 31, map.firstModMapKey & 0xff)
  patch8(w, 32, map.nModMapKeys & 0xff)
  patch8(w, 33, map.totalModMapKeys & 0xff)
  patch8(w, 34, map.firstVModMapKey & 0xff)
  patch8(w, 35, map.nVModMapKeys & 0xff)
  patch8(w, 36, map.totalVModMapKeys & 0xff)
  patch8(w, 37, 0)
  w.patch_u16(38, map.virtualMods)
}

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
