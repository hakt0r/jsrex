// XKEYBOARD 1.0 — extension entry, dispatcher and read-only requests.

import { XKB, XKB_STATE } from 'rt:x11/server/protocol/xkb.js'
import { KEY_TYPES, key_name } from 'rt:x11/server/keymap.js'
import { change_property } from 'rt:x11/server/properties.js'
import {
  DEVICE_ID, ENABLED_CONTROLS, KEYCODE_COUNT, KEYCODE_FIRST, KEYCODE_LAST, NAMES_ORDER,
  NAMES_PRESENT, VIRTUAL_MODS_MASK, VIRTUAL_MOD_NAMES,
  emit_controls_notify, emit_map_notify, emit_state_notify, install_hooks, names_for, write_get_map,
} from './xkb-wire.js'
import {
  set_map, get_indicator_map, set_indicator_map, get_compat_map, set_compat_map, set_names,
  get_geometry, set_geometry, get_kbd_by_name, set_device_info, set_debugging_flags,
} from './xkb-mutators.js'

const RULES = 'evdev'
const MODEL = 'pc105'
const LAYOUT = 'us'
const VARIANT = ''
const OPTIONS = ''
const RULES_NAMES = Object.freeze([RULES, MODEL, LAYOUT, VARIANT, OPTIONS])

const REPEAT_MASK = 0x01
const PER_CLIENT_FLAGS = 0x1f

const keyboard_state = (state) => state.hooks.ext?.input?.keyboard_state?.(state) ?? {}
const set_repeat = (state, delay, interval) => state.hooks.ext?.input?.set_repeat?.(state, delay, interval) ?? null

const patch8 = (w, offset, value) => {
  const next = w.at(offset + 1)
  w.patch_u16(offset, w.little ? (value & 0xff) | (next << 8) : ((value & 0xff) << 8) | next)
}

export const extension = {
  name: 'XKEYBOARD',
  handle(ctx) {
    install_hooks(ctx.state)
    try {
      return route(ctx)
    } catch {
      return ctx.bad()
    }
  },
}

const route = (ctx) => {
  const request = ctx.req.r
  switch (ctx.req.data) {
    case XKB.UseExtension: return use_extension(ctx, request)
    case XKB.SelectEvents: return select_events(ctx, request)
    case XKB.Bell: return bell(ctx, request)
    case XKB.GetState: return get_state(ctx)
    case XKB.LatchLockState: return latch_lock_state(ctx, request)
    case XKB.GetControls: return get_controls(ctx)
    case XKB.SetControls: return set_controls(ctx, request)
    case XKB.GetMap: return get_map(ctx, request)
    case XKB.SetMap: return set_map(ctx, request)
    case XKB.GetIndicatorMap: return get_indicator_map(ctx, request)
    case XKB.SetIndicatorMap: return set_indicator_map(ctx, request)
    case XKB.GetCompatMap: return get_compat_map(ctx, request)
    case XKB.SetCompatMap: return set_compat_map(ctx, request)
    case XKB.GetNames: return get_names(ctx, request)
    case XKB.SetNames: return set_names(ctx, request)
    case XKB.GetGeometry: return get_geometry(ctx, request)
    case XKB.SetGeometry: return set_geometry(ctx, request)
    case XKB.GetKbdByName: return get_kbd_by_name(ctx, request)
    case XKB.PerClientFlags: return per_client_flags(ctx, request)
    case XKB.GetDeviceInfo: return get_device_info(ctx, request)
    case XKB.SetDeviceInfo: return set_device_info(ctx, request)
    case XKB.SetDebuggingFlags: return set_debugging_flags(ctx, request)
    default: return ctx.bad()
  }
}

const use_extension = (ctx, request) => {
  request.rest()
  ensure_rules(ctx)
  const [major, minor] = ctx.extension.version
  return ctx.reply(1, (w) => { w.u16(major); w.u16(minor) })
}

const ensure_rules = (ctx) => {
  if (ctx.state.rulesNamesSet === true) return
  const root = ctx.state.resources.get(ctx.state.screen.root)
  if (root === undefined) return
  const atom = ctx.atom('_XKB_RULES_NAMES')
  const type = ctx.atom('STRING')
  const data = new TextEncoder().encode(RULES_NAMES.join('\0'))
  change_property(ctx.state, root, atom, type, 8, data, 0)
  ctx.state.rulesNamesSet = true
}

const selections = (state) => state.xkbSelections ?? (state.xkbSelections = new Map())

const client_selection = (state, client) => {
  const table = selections(state)
  const current = table.get(client.id) ?? { events: 0, map: 0 }
  table.set(client.id, current)
  return current
}

const select_events = (ctx, request) => {
  request.u16()
  request.u16()
  const clear = request.u16()
  const selectAll = request.u16()
  const affectMap = request.u16()
  const map = request.u16()
  request.rest()
  const selection = client_selection(ctx.state, ctx.client)
  selection.events = ((selection.events & ~clear) | selectAll) & 0xfff
  selection.map = ((selection.map & ~affectMap) | (map & affectMap)) & 0xff
  if (selection.map !== 0) emit_map_notify(ctx.state)
  return null
}

const bell = (_ctx, request) => {
  request.rest()
  return null
}

const get_state = (ctx) => {
  const state = keyboard_state(ctx.state)
  return ctx.reply(DEVICE_ID, (w) => {
    w.length = 8
    w.u8(state.mods).u8(state.baseMods).u8(state.latchedMods).u8(state.lockedMods)
    w.u8(state.group).u8(state.lockedGroup).i16(state.baseGroup).i16(state.latchedGroup)
    w.u8(state.compatState).u8(state.grabMods).u8(state.compatGrabMods)
    w.u8(state.lookupMods).u8(state.compatLookupMods)
    w.u8(0).u16(state.ptrBtnState).u16(0).u32(0)
  })
}

const get_controls = (ctx) => {
  const keyboard = ctx.state.input.keyboard
  return ctx.reply(DEVICE_ID, (w) => {
    w.u8(1).u8(1).u8(0).u8(0)
    w.u8(0).u8(0).u8(0).u8(0)
    w.u16(0).u16(0)
    w.u16(keyboard.repeatDelay).u16(keyboard.repeatInterval)
    w.u16(0).u16(0).u16(0).u16(0)
    w.u16(0).u16(0).i16(0)
    w.u16(0).u16(0).u16(0).u16(0)
    w.pad(2)
    w.u32(0).u32(0).u32(keyboard.repeatEnabled ? ENABLED_CONTROLS : ENABLED_CONTROLS & ~REPEAT_MASK)
    w.bytes(per_key_repeat(keyboard.repeatEnabled))
  })
}

const per_key_repeat = (enabled) => {
  const bytes = new Uint8Array(32)
  if (enabled) bytes.fill(0xff)
  return bytes
}

const latch_lock_state = (ctx, request) => {
  const keyboard = ctx.state.input.keyboard
  request.u16()
  const affectLocks = request.u8()
  const modLocks = request.u8()
  const lockGroup = request.u8()
  const groupLock = request.u8()
  const affectLatches = request.u8()
  const modLatches = request.u8()
  request.u8()
  const latchGroup = request.u8()
  const groupLatch = request.i16()
  if (affectLocks !== 0) keyboard.lockedMods = modLocks & 0xff
  if (affectLatches !== 0) keyboard.latchedMods = modLatches & 0xff
  if (lockGroup !== 0) keyboard.lockedGroup = groupLock & 0xff
  if (latchGroup !== 0) keyboard.group = groupLatch & 0xff
  emit_state_notify(ctx.state, XKB_STATE.ModifierState | XKB_STATE.ModifierLatch | XKB_STATE.ModifierLock)
  return null
}

const set_controls = (ctx, request) => {
  const keyboard = ctx.state.input.keyboard
  request.u16()
  request.u8().u8().u8().u8()
  request.u16().u16().u16().u16()
  request.u8().u8().u16().u16()
  request.u32()
  const enabled = request.u32()
  const change = request.u32()
  const delay = request.u16()
  const interval = request.u16()
  if ((change & REPEAT_MASK) !== 0) keyboard.repeatEnabled = (enabled & REPEAT_MASK) !== 0
  set_repeat(ctx.state, delay, interval)
  emit_controls_notify(ctx.state, change)
  return null
}

const get_map = (ctx, request) => {
  request.u16()
  request.u16()
  request.rest()
  return ctx.reply(DEVICE_ID, (w) => write_get_map(w, ctx.state))
}

// nLevelsPerType must equal each type's level count: xkbcommon compares it
// against the type's numLevels and refuses the whole keymap when they differ.
const level_name_count = () => KEY_TYPES.reduce((total, type) => total + type.levels, 0)
const LEVEL_NAMES = Object.freeze(['Level1', 'Level2', 'Level3', 'Level4', 'Level5'])

const get_names = (ctx, request) => {
  request.u16()
  request.u16()
  request.u32()
  request.rest()
  ensure_rules(ctx)
  const names = names_for(ctx.state)
  const which = NAMES_PRESENT
  return ctx.reply(DEVICE_ID, (w) => {
    w.patch_u32(8, which)
    patch8(w, 12, KEYCODE_FIRST)
    patch8(w, 13, KEYCODE_LAST)
    patch8(w, 14, KEY_TYPES.length)
    patch8(w, 15, 0)
    w.patch_u16(16, VIRTUAL_MODS_MASK)
    patch8(w, 18, KEYCODE_FIRST)
    patch8(w, 19, KEYCODE_COUNT)
    w.patch_u32(20, 0)
    patch8(w, 24, 0)
    patch8(w, 25, 0)
    w.patch_u16(26, level_name_count())
    w.patch_u32(28, 0)
    w.length = 32
    for (const name of NAMES_ORDER) w.u32(ctx.atom(names[name]))
    for (const type of KEY_TYPES) w.u32(ctx.atom(type.name))
    for (const type of KEY_TYPES) w.u8(type.levels)
    w.align()
    for (const type of KEY_TYPES) {
      for (let level = 0; level < type.levels; level++) w.u32(ctx.atom(LEVEL_NAMES[level]))
    }
    for (const name of VIRTUAL_MOD_NAMES) w.u32(ctx.atom(name))
    for (let code = KEYCODE_FIRST; code <= KEYCODE_LAST; code++) w.string8(key_name(code))
  })
}

const per_client_flags = (ctx, request) => {
  request.u16()
  request.u16()
  const change = request.u32()
  const value = request.u32()
  request.u32()
  const autoCtrls = request.u32()
  const autoCtrlValues = request.u32()
  const applied = value & change & PER_CLIENT_FLAGS
  return ctx.reply(DEVICE_ID, (w) => {
    w.u32(PER_CLIENT_FLAGS).u32(applied).u32(autoCtrls).u32(autoCtrlValues).u32(0).u32(0)
  })
}

const get_device_info = (ctx, request) => {
  request.rest()
  return ctx.reply(DEVICE_ID, (w) => {
    w.u16(0x3).u16(0x3).u16(1).u16(1)
    w.u8(1).u8(0).u8(0).u8(0)
    w.u8(0).u8(0)
    w.u16(0).u16(0).pad(2)
    w.u32(0).u16(0)
  })
}
