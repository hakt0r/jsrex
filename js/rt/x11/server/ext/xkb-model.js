import {
  KEYCODE_MAX, KEYCODE_MIN, KEYSYM, KEY_TYPES, MODIFIER_BITS, MODIFIER_KEYCODES, MODIFIER_NAMES,
  key_type_entries, key_type_levels, symbols_for, xkb_type_for,
} from 'rt:x11/server/keymap.js'

export const NO_ACTION = Uint8Array.of(0, 0, 0, 0, 0, 0, 0, 0)

const pad_action = (type, data) => Uint8Array.of(type, ...Array.from({ length: 7 }, (_, i) => data[i] ?? 0))

export const action_set_mods = (realMods, flags = 0) => pad_action(1, [flags, realMods & 0xff, realMods & 0xff, 0, 0])
export const action_latch_mods = (realMods, flags = 0) => pad_action(2, [flags, realMods & 0xff, realMods & 0xff, 0, 0])
export const action_lock_mods = (realMods, flags = 0) => pad_action(3, [flags, realMods & 0xff, realMods & 0xff, 0, 0])
export const action_set_group = (group, flags = 0) => pad_action(4, [flags, group & 0xff])
export const action_latch_group = (group, flags = 0) => pad_action(5, [flags, group & 0xff])
export const action_lock_group = (group, flags = 0) => pad_action(6, [flags, group & 0xff])

const signed_byte = (value) => (value << 24) >> 24

export const decode_action = (action) => {
  if (action === null || action === undefined || action[0] === 0) return { type: 0 }
  const type = action[0]
  if (type <= 3) {
    return { type, flags: action[1], mask: action[2], realMods: action[3], vmods: (action[4] << 8) | action[5] }
  }
  if (type <= 6) return { type, flags: action[1], group: signed_byte(action[2]) }
  return { type }
}

export const mods_from_keysym = (keysym) => {
  if (keysym === KEYSYM.Shift_L || keysym === KEYSYM.Shift_R) return 'shift'
  if (keysym === KEYSYM.Caps_Lock) return 'lock'
  if (keysym === KEYSYM.Control_L || keysym === KEYSYM.Control_R) return 'control'
  if (keysym === KEYSYM.Alt_L || keysym === KEYSYM.Alt_R || keysym === KEYSYM.Meta_L || keysym === KEYSYM.Meta_R) return 'mod1'
  if (keysym === KEYSYM.Num_Lock) return 'mod2'
  if (keysym === KEYSYM.Scroll_Lock) return 'mod3'
  if (keysym === KEYSYM.Super_L || keysym === KEYSYM.Super_R) return 'mod4'
  if (keysym === KEYSYM.ISO_Level3_Shift || keysym === KEYSYM.ISO_Level3_Latch || keysym === KEYSYM.ISO_Level3_Lock) return 'mod5'
  return null
}

export const VMOD_BY_KEYSYM = new Map([
  [KEYSYM.Num_Lock, 'NumLock'],
  [KEYSYM.Alt_L, 'Alt'],
  [KEYSYM.Alt_R, 'Alt'],
  [KEYSYM.Meta_L, 'Meta'],
  [KEYSYM.Meta_R, 'Hyper'],
  [KEYSYM.ISO_Level3_Shift, 'LevelThree'],
  [KEYSYM.ISO_Level3_Latch, 'LevelThree'],
  [KEYSYM.ISO_Level3_Lock, 'LevelThree'],
  [KEYSYM.Super_L, 'Super'],
  [KEYSYM.Super_R, 'Super'],
  [KEYSYM.ISO_Level5_Shift, 'LevelFive'],
  [KEYSYM.Scroll_Lock, 'ScrollLock'],
])

export const standard_compat = (groups = 1) => {
  const lastGroup = Math.max(0, Math.min(3, groups - 1))
  const entries = [
    [KEYSYM.Shift_L, action_set_mods(MODIFIER_BITS.shift, 1)],
    [KEYSYM.Shift_R, action_set_mods(MODIFIER_BITS.shift, 1)],
    [KEYSYM.Control_L, action_set_mods(MODIFIER_BITS.control, 1)],
    [KEYSYM.Control_R, action_set_mods(MODIFIER_BITS.control, 1)],
    [KEYSYM.Alt_L, action_set_mods(MODIFIER_BITS.mod1, 1)],
    [KEYSYM.Alt_R, action_set_mods(MODIFIER_BITS.mod1, 1)],
    [KEYSYM.Meta_L, action_set_mods(MODIFIER_BITS.mod1, 1)],
    [KEYSYM.Meta_R, action_set_mods(MODIFIER_BITS.mod1, 1)],
    [KEYSYM.Super_L, action_set_mods(MODIFIER_BITS.mod4, 1)],
    [KEYSYM.Super_R, action_set_mods(MODIFIER_BITS.mod4, 1)],
    [KEYSYM.Caps_Lock, action_lock_mods(MODIFIER_BITS.lock)],
    [KEYSYM.Num_Lock, action_lock_mods(MODIFIER_BITS.mod2)],
    [KEYSYM.Scroll_Lock, action_lock_mods(MODIFIER_BITS.mod3)],
    [KEYSYM.ISO_Level3_Shift, action_set_mods(MODIFIER_BITS.mod5, 1)],
    [KEYSYM.ISO_Level3_Latch, action_latch_mods(MODIFIER_BITS.mod5)],
    [KEYSYM.ISO_Level3_Lock, action_lock_mods(MODIFIER_BITS.mod5)],
    [KEYSYM.ISO_Next_Group, action_lock_group(1)],
    [KEYSYM.ISO_Prev_Group, action_lock_group(-1)],
    [KEYSYM.ISO_First_Group, action_lock_group(0, 4)],
    [KEYSYM.ISO_Last_Group, action_lock_group(lastGroup, 4)],
    [KEYSYM.Mode_switch, action_set_group(1)],
    [KEYSYM.ISO_Group_Latch, action_latch_group(1)],
  ]
  return entries.map(([sym, action]) => ({
    sym, mods: 0xff, match: 1, virtualMod: 0xff, flags: 0, action,
  }))
}

const unique_sorted = (values) => [...new Set(values)].sort((left, right) => left - right)

export const type_from_masks = (levelMasks) => {
  const levels = Math.max(1, levelMasks.length)
  const entries = []
  let mask = 0
  for (let level = 0; level < levels; level++) {
    for (const value of unique_sorted(levelMasks[level] ?? [0])) {
      if (value === 0) continue
      entries.push({ active: 1, mask: value, level, realMods: value, vmods: 0 })
      mask |= value
    }
  }
  entries.sort((left, right) => left.level - right.level || left.mask - right.mask)
  const sig = levelMasks.map((masks) => unique_sorted(masks ?? [0]).join(',')).join('|')
  return { sig, mask, realMods: mask, vmods: 0, levels, entries, preserve: null }
}

const named_type = (spec) => {
  const masks = spec.entries.map((entry) => `${entry.mask}:${entry.level}`).join(',')
  if (spec.levels === 1 && masks === '') return 'ONE_LEVEL'
  if (spec.levels === 2 && masks === '1:1') return 'TWO_LEVEL'
  if (spec.levels === 2 && masks === '1:1,2:1') return 'ALPHABETIC'
  if (spec.levels === 2 && masks === '16:1') return 'KEYPAD'
  if (spec.levels === 4 && masks === '1:1,128:2,129:3') return 'FOUR_LEVEL'
  return null
}

export const create_type_registry = () => {
  const types = []
  const by_sig = new Map()
  const by_name = new Map()
  const add = (spec, name = null) => {
    const existing = by_sig.get(spec.sig)
    if (existing !== undefined) return existing
    const index = types.length
    const resolved = name ?? named_type(spec) ?? `TYPE_${index}`
    types.push({ ...spec, name: resolved })
    by_sig.set(spec.sig, index)
    if (!by_name.has(resolved)) by_name.set(resolved, index)
    return index
  }
  return {
    types,
    add,
    index_of: (spec) => add(spec),
    named: (name, spec) => {
      if (by_name.has(name)) return by_name.get(name)
      return add(spec, name)
    },
  }
}

const seed_builtin_types = (registry) => {
  for (const type of KEY_TYPES) {
    const entries = key_type_entries(type.name)
    const masks = Array.from({ length: type.levels }, () => [])
    masks[0].push(0)
    for (const [mask, level] of entries) masks[level].push(mask)
    registry.named(type.name, type_from_masks(masks))
  }
}

export const key_record = ({ code, groups, levelMasks, registry }) => {
  const kt = []
  const syms = []
  let width = 1
  for (let group = 0; group < groups.length; group++) {
    const spec = type_from_masks(levelMasks[group] ?? [[0]])
    kt.push(registry.index_of(spec))
    const groupSyms = groups[group] ?? []
    syms.push(groupSyms)
    width = Math.max(width, groupSyms.length, spec.levels)
  }
  return { code, kt, groups: syms, width, groupCount: syms.length, actions: null, mods: 0, vmods: 0, explicit: 0, repeat: true }
}

export const attach_actions = (model) => {
  const by_sym = new Map()
  for (const entry of model.compat) if (!by_sym.has(entry.sym)) by_sym.set(entry.sym, entry.action)
  for (const key of model.keys.values()) {
    const slots = new Array(key.width * key.groupCount).fill(NO_ACTION)
    let any = false
    for (let group = 0; group < key.groupCount; group++) {
      const syms = key.groups[group] ?? []
      for (let level = 0; level < key.width; level++) {
        const action = by_sym.get(syms[level] ?? 0)
        if (action !== undefined) {
          slots[group * key.width + level] = action
          any = true
        }
      }
    }
    key.actions = any ? slots : null
  }
  return model
}

export const attach_modifiers = (model, virtual = null) => {
  const map = { shift: [], lock: [], control: [], mod1: [], mod2: [], mod3: [], mod4: [], mod5: [] }
  for (const key of model.keys.values()) {
    const sym = key.groups[0]?.[0] ?? 0
    const name = mods_from_keysym(sym)
    if (name !== null && !map[name].includes(key.code)) map[name].push(key.code)
  }
  for (const name of MODIFIER_NAMES) map[name].sort((left, right) => left - right)
  model.modmap = map
  model.vmods = virtual ?? { mask: 0x0f, names: ['NumLock', 'Alt', 'LevelThree', 'ScrollLock'], map: [0x10, 0x08, 0x80, 0x20], keymap: [[64, 2], [77, 1], [78, 8], [108, 4]] }
  for (const key of model.keys.values()) {
    const name = VMOD_BY_KEYSYM.get(key.groups[0]?.[0] ?? 0)
    const bit = model.vmods.names.indexOf(name)
    if (bit >= 0) key.vmods = 1 << bit
  }
  if (virtual !== null) {
    model.vmods.keymap = []
    for (const key of model.keys.values()) if (key.vmods !== 0) model.vmods.keymap.push([key.code, key.vmods])
  }
  return model
}

export const default_indicators = () => [
  { name: 'Caps Lock', flags: 0, whichGroups: 0, groups: 0, whichMods: 4, mods: 0x02, realMods: 0x02, vmods: 0, ctrls: 0 },
  { name: 'Num Lock', flags: 0, whichGroups: 0, groups: 0, whichMods: 4, mods: 0x10, realMods: 0x10, vmods: 0, ctrls: 0 },
  { name: 'Scroll Lock', flags: 0, whichGroups: 0, groups: 0, whichMods: 4, mods: 0x20, realMods: 0x20, vmods: 0, ctrls: 0 },
]

export const finalize_model = (model) => {
  model.indicators = model.indicators ?? default_indicators()
  model.compat = model.compat ?? standard_compat(model.groups)
  model.width = Math.max(4, ...Array.from(model.keys.values(), (key) => key.width))
  return attach_actions(model)
}

let builtin = null

export const builtin_model = () => {
  if (builtin !== null) return builtin
  const registry = create_type_registry()
  seed_builtin_types(registry)
  const keys = new Map()
  for (let code = KEYCODE_MIN; code <= KEYCODE_MAX; code++) {
    const typeName = xkb_type_for(code)
    const levels = key_type_levels(code)
    const syms = symbols_for(code).slice(0, levels)
    const entries = key_type_entries(typeName)
    const masks = Array.from({ length: levels }, () => [])
    masks[0].push(0)
    for (const [mask, level] of entries) masks[level].push(mask)
    const spec = type_from_masks(masks)
    const index = registry.named(typeName, spec)
    const width = Math.max(levels, syms.length)
    keys.set(code, {
      code, kt: [index], groups: [syms], width, groupCount: 1,
      actions: null, mods: 0, vmods: 0, explicit: 0, repeat: true,
    })
  }
  const modmap = Object.fromEntries(MODIFIER_NAMES.map((name) => [name, Array.from(MODIFIER_KEYCODES[name])]))
  const model = {
    rules: 'evdev', model: 'pc105', layout: 'us', variant: '', options: '',
    groups: 1, groupNames: ['English (US)'],
    types: registry.types, keys, modmap,
    vmods: { mask: 0x0f, names: ['NumLock', 'Alt', 'LevelThree', 'ScrollLock'], map: [0x10, 0x08, 0x80, 0x20], keymap: [[64, 2], [77, 1], [78, 8], [108, 4]] },
    compat: standard_compat(1), indicators: default_indicators(), width: 4,
  }
  attach_modifiers(model)
  builtin = finalize_model(model)
  return builtin
}

export const clone_model = (model) => ({
  ...model,
  types: model.types.map((type) => ({ ...type, entries: type.entries.map((entry) => ({ ...entry })) })),
  keys: new Map(Array.from(model.keys, ([code, key]) => [code, {
    ...key, kt: [...key.kt], groups: key.groups.map((group) => [...group]),
    actions: key.actions === null || key.actions === undefined ? null : key.actions.map((action) => Uint8Array.from(action)),
  }])),
  modmap: Object.fromEntries(Object.entries(model.modmap ?? {}).map(([name, codes]) => [name, [...codes]])),
  vmods: {
    ...(model.vmods ?? { mask: 0, names: [], map: [], keymap: [] }),
    names: [...(model.vmods?.names ?? [])], map: [...(model.vmods?.map ?? [])],
    keymap: (model.vmods?.keymap ?? []).map((entry) => [...entry]),
  },
  compat: (model.compat ?? []).map((entry) => ({ ...entry, action: Uint8Array.from(entry.action) })),
  indicators: (model.indicators ?? []).map((entry) => ({ ...entry })),
})

export const core_symbols = (model, keycode, group = 0) => {
  const key = model.keys.get(keycode)
  if (key === undefined) return []
  const count = Math.max(1, key.groupCount)
  const index = ((group % count) + count) % count
  return key.groups[index] ?? []
}
