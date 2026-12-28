import { XKB, XKB_ERROR } from 'rt:x11/server/protocol/xkb.js'
import { key_name } from 'rt:x11/server/keymap.js'
import { change_property } from 'rt:x11/server/properties.js'
import { keyboard_of } from 'rt:x11/server/input/masters.js'
import { latch_lock_state, model_of_state } from './xkb-state.js'
import {
  ENABLED_CONTROLS, KEYCODE_COUNT, KEYCODE_FIRST, KEYCODE_LAST, NAMES_ORDER,
  emit_controls_notify, emit_map_notify, emit_state_notify, install_hooks, model_names, read_get_map_request,
  resolve_xkb_master, write_get_map, xkb_device_id,
} from './xkb-wire.js'
import {
  get_geometry, set_geometry, get_kbd_by_name, set_device_info, set_debugging_flags,
  set_map, set_indicator_map, set_named_indicator, set_compat_map, set_names,
} from './xkb-mutators.js'
import {
  get_compat_map, get_indicator_map, get_indicator_state, get_named_indicator,
} from './xkb-indicators.js'

const REPEAT_MASK = 0x01
const PER_CLIENT_FLAGS = 0x1f
const SUPPORTED_NAMES = 0x3f | 0x40 | 0x80 | 0x200 | 0x800 | 0x1000

const keyboard_state = (state, master = null) => state.hooks.ext?.input?.keyboard_state?.(state, master) ?? {}
const set_repeat = (state, delay, interval, master = null) =>
  state.hooks.ext?.input?.set_repeat?.(state, delay, interval, master) ?? null
const bad_keyboard = (ctx, id) => ctx.error((ctx.extension?.firstError ?? 0) + XKB_ERROR.BadKeyboard, id)
const master_for = (state, spec) => {
  const master = resolve_xkb_master(state, spec)
  if (master === null && (state.input?.masters instanceof Map) && spec !== 0 && spec !== 0x100) return undefined
  return master
}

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
    case XKB.GetState: return get_state(ctx, request)
    case XKB.LatchLockState: return latch_lock(ctx, request)
    case XKB.GetControls: return get_controls(ctx, request)
    case XKB.SetControls: return set_controls(ctx, request)
    case XKB.GetMap: return get_map(ctx, request)
    case XKB.SetMap: return set_map(ctx, request)
    case XKB.GetCompatMap: return get_compat_map(ctx, request)
    case XKB.SetCompatMap: return set_compat_map(ctx, request)
    case XKB.GetIndicatorState: return get_indicator_state(ctx, request)
    case XKB.GetIndicatorMap: return get_indicator_map(ctx, request)
    case XKB.SetIndicatorMap: return set_indicator_map(ctx, request)
    case XKB.GetNamedIndicator: return get_named_indicator(ctx, request)
    case XKB.SetNamedIndicator: return set_named_indicator(ctx, request)
    case XKB.GetNames: return get_names(ctx, request)
    case XKB.SetNames: return set_names(ctx, request)
    case XKB.GetGeometry: return get_geometry(ctx, request)
    case XKB.SetGeometry: return set_geometry(ctx, request)
    case XKB.GetKbdByName: return get_kbd_by_name(ctx, request)
    case XKB.PerClientFlags: return per_client_flags(ctx, request)
    case XKB.GetDeviceInfo: return get_device_info(ctx, request)
    case XKB.SetDeviceInfo: return set_device_info(ctx, request)
    case XKB.SetDebuggingFlags: return set_debugging_flags(ctx, request)
    case XKB.ListComponents: return list_components(ctx, request)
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
  const model = model_of_state(ctx.state)
  const names = [model.rules ?? 'evdev', model.model ?? 'pc105', model.layout ?? 'us', model.variant ?? '', model.options ?? '']
  const atom = ctx.atom('_XKB_RULES_NAMES')
  const type = ctx.atom('STRING')
  const data = new TextEncoder().encode(names.join('\0'))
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

const get_state = (ctx, request) => {
  if (request.remaining < 2) {
    const state = keyboard_state(ctx.state)
    return ctx.reply(3, (w) => write_state_reply(w, state))
  }
  const spec = request.u16()
  if (request.remaining >= 2) request.u16()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const state = keyboard_state(ctx.state, master)
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => write_state_reply(w, state))
}

const write_state_reply = (w, state) => {
  w.u8(state.mods).u8(state.baseMods).u8(state.latchedMods).u8(state.lockedMods)
  w.u8(state.group).u8(state.lockedGroup).i16(state.baseGroup).i16(state.latchedGroup)
  w.u8(state.compatState).u8(state.grabMods).u8(state.compatGrabMods)
  w.u8(state.lookupMods).u8(state.compatLookupMods)
  w.u8(0).u16(state.ptrBtnState).u16(0).u32(0)
}

const per_key_repeat = (enabled) => {
  const bytes = new Uint8Array(32)
  if (enabled) bytes.fill(0xff)
  return bytes
}

const get_controls = (ctx, request) => {
  const spec = request.remaining >= 2 ? request.u16() : 0
  if (request.remaining >= 2) request.u16()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const keyboard = keyboard_of(ctx.state, master) ?? ctx.state.input.keyboard
  const model = model_of_state(ctx.state)
  const groups = Math.max(1, Math.min(4, model.groups ?? 1))
  const enabled = keyboard.repeatEnabled ? ENABLED_CONTROLS : ENABLED_CONTROLS & ~REPEAT_MASK
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.u8(0).u8(groups).u8(0).u8(0)
    w.u8(0).u8(0).u8(0).u8(0)
    w.u16(0).u16(0)
    w.u16(keyboard.repeatDelay).u16(keyboard.repeatInterval)
    w.u16(0).u16(0)
    w.u16(0).u16(0)
    w.u16(0).u16(0)
    w.i16(0)
    w.u16(0).u16(0)
    w.u16(0).u16(0)
    w.pad(2)
    w.u32(0).u32(0)
    w.u32(enabled)
    w.bytes(per_key_repeat(keyboard.repeatEnabled))
  })
}

const set_controls = (ctx, request) => {
  const spec = request.u16()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const keyboard = keyboard_of(ctx.state, master) ?? ctx.state.input.keyboard
  for (let index = 0; index < 4; index++) request.u8()
  for (let index = 0; index < 4; index++) request.u16()
  request.u8()
  request.u8()
  request.u16()
  request.u16()
  const affectEnabled = request.u32()
  const enabled = request.u32()
  const change = request.u32()
  const delay = request.u16()
  const interval = request.u16()
  request.rest()
  if ((affectEnabled & REPEAT_MASK) !== 0) keyboard.repeatEnabled = (enabled & REPEAT_MASK) !== 0
  if ((change & REPEAT_MASK) !== 0 || delay > 0 || interval > 0) set_repeat(ctx.state, delay, interval, master)
  emit_controls_notify(ctx.state, change, master)
  return null
}

const latch_lock = (ctx, request) => {
  const spec = request.u16()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const affectModLocks = request.u8()
  const modLocks = request.u8()
  const lockGroup = request.u8() !== 0
  const groupLock = request.u8()
  const affectModLatches = request.u8()
  const modLatches = request.u8()
  request.u8()
  const latchGroup = request.u8() !== 0
  const groupLatch = request.i16()
  const changed = latch_lock_state(ctx.state, {
    affectModLocks, modLocks, lockGroup, groupLock, affectModLatches, modLatches, latchGroup, groupLatch,
  }, master)
  emit_state_notify(ctx.state, changed, 0, master)
  return null
}

const get_map = (ctx, request) => {
  const parsed = read_get_map_request(request)
  request.rest()
  const master = master_for(ctx.state, parsed.deviceSpec)
  if (master === undefined) return bad_keyboard(ctx, parsed.deviceSpec)
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => write_get_map(w, ctx.state, parsed))
}

const level_names = (type) => Array.from({ length: type.levels }, (_, level) => `Level${level + 1}`)

const get_names = (ctx, request) => {
  const spec = request.u16()
  request.u16()
  const requested = request.u32()
  request.rest()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  ensure_rules(ctx)
  const state = ctx.state
  const model = model_of_state(state)
  const names = { ...model_names(state), ...(state.xkbNames ?? {}) }
  const which = requested & SUPPORTED_NAMES
  const types = model.types ?? []
  const totalLevels = types.reduce((total, type) => total + type.levels, 0)
  const vmodsMask = (which & 0x800) !== 0 ? (model.vmods?.mask ?? 0) : 0
  const groupCount = (which & 0x1000) !== 0 ? Math.max(1, model.groups ?? 1) : 0
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.length = 32
    w.patch_u32(8, which)
    patch8(w, 12, KEYCODE_FIRST)
    patch8(w, 13, KEYCODE_LAST)
    patch8(w, 14, types.length)
    patch8(w, 15, groupCount)
    w.patch_u16(16, vmodsMask)
    patch8(w, 18, KEYCODE_FIRST)
    patch8(w, 19, (which & 0x200) !== 0 ? KEYCODE_COUNT : 0)
    w.patch_u32(20, 0)
    patch8(w, 24, 0)
    patch8(w, 25, 0)
    w.patch_u16(26, (which & 0x80) !== 0 ? totalLevels : 0)
    w.patch_u32(28, 0)
    for (let index = 0; index < NAMES_ORDER.length; index++) {
      if ((which & (1 << index)) !== 0) w.u32(ctx.atom(names[NAMES_ORDER[index]]))
    }
    if ((which & 0x40) !== 0) for (const type of types) w.u32(ctx.atom(type.name))
    if ((which & 0x80) !== 0) {
      for (const type of types) w.u8(type.levels)
      w.align()
      for (const type of types) for (const name of level_names(type)) w.u32(ctx.atom(name))
    }
    if ((which & 0x800) !== 0) {
      for (let bit = 0; bit < 16; bit++) {
        if ((vmodsMask & (1 << bit)) === 0) continue
        w.u32(ctx.atom(model.vmods?.names?.[bit] ?? `VMod${bit}`))
      }
    }
    if ((which & 0x1000) !== 0) {
      for (let group = 0; group < groupCount; group++) {
        w.u32(ctx.atom(model.groupNames?.[group] ?? `Group${group + 1}`))
      }
    }
    if ((which & 0x200) !== 0) {
      for (let code = KEYCODE_FIRST; code <= KEYCODE_LAST; code++) w.string8(key_name(code))
    }
  })
}

const per_client_flags = (ctx, request) => {
  const spec = request.u16()
  request.u16()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const change = request.u32()
  const value = request.u32()
  request.u32()
  const autoCtrls = request.u32()
  const autoCtrlValues = request.u32()
  request.rest()
  const applied = (value & change & PER_CLIENT_FLAGS) >>> 0
  if (ctx.state.xkbPerClient === undefined) ctx.state.xkbPerClient = new Map()
  ctx.state.xkbPerClient.set(ctx.client.id, applied)
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.u32(PER_CLIENT_FLAGS).u32(applied).u32(autoCtrls).u32(autoCtrlValues).u32(0).u32(0)
  })
}

const get_device_info = (ctx, request) => {
  const spec = request.u16()
  request.u16()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const allBtns = request.u8()
  const firstBtn = request.u8()
  const nBtns = request.u8()
  request.u8()
  request.u16()
  request.u16()
  request.rest()
  const model = model_of_state(ctx.state)
  const indicators = model.indicators?.length ?? 0
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.u16(0x3).u16(0x3).u16(0).u16(indicators)
    w.u8(firstBtn).u8(allBtns !== 0 ? 0 : nBtns).u8(0).u8(0)
    w.u8(5).u8(1).u16(3).u16(0)
    w.u16(0).u32(0)
  })
}

const list_components = (ctx, request) => {
  request.rest()
  return ctx.reply(3, (w) => {
    w.u16(1).u16(1).u16(1).u16(1).u16(1).u16(0).u16(0).u16(0)
    w.u32(0).u32(0)
  })
}

