import { XKB_ERROR } from 'rt:x11/server/protocol/xkb.js'
import { model_of_state } from './xkb-state.js'
import {
  indicator_maps_of, indicator_store, resolve_xkb_master, snapshot_for, xkb_device_id,
} from './xkb-wire.js'
import {
  GET_COMPAT_FIELDS, GET_NAMED_FIELDS, popcount, read_fields,
} from './xkb-codec.js'

const bad_keyboard = (ctx, id) => ctx.error((ctx.extension?.firstError ?? 0) + XKB_ERROR.BadKeyboard, id)

const master_for = (state, spec) => {
  const master = resolve_xkb_master(state, spec)
  if (master === null && (state.input?.masters instanceof Map) && spec !== 0 && spec !== 0x100) return undefined
  return master
}

export const group_compat_default = () => [
  { mask: 0, realMods: 0, vmods: 0 },
  { mask: 0x80, realMods: 0x80, vmods: 0 },
  { mask: 0x80, realMods: 0x80, vmods: 0 },
  { mask: 0x80, realMods: 0x80, vmods: 0 },
]

const compat_of = (state) => {
  const model = model_of_state(state)
  const stored = state.xkbCompat
  return {
    interps: stored?.symInterps ?? model.compat,
    groups: stored?.groupCompat ?? group_compat_default(),
  }
}

export const get_compat_map = (ctx, request) => {
  const { device, groups, getAllSI, firstSI, nSI } = read_fields(request, GET_COMPAT_FIELDS)
  request.rest()
  const master = master_for(ctx.state, device)
  if (master === undefined) return bad_keyboard(ctx, device)
  const compat = compat_of(ctx.state)
  const all = compat.interps
  const first = Math.max(0, Math.min(firstSI, all.length))
  const count = getAllSI !== 0 ? all.length - first : Math.min(nSI || all.length - first, all.length - first)
  const returnGroups = (groups === 0 ? 0x0f : groups) & 0x0f
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.length = 32
    const set8 = (offset, value) => {
      const next = w.at(offset + 1)
      w.patch_u16(offset, w.little ? (value & 0xff) | (next << 8) : ((value & 0xff) << 8) | next)
    }
    set8(8, returnGroups)
    w.patch_u16(10, first)
    w.patch_u16(12, count)
    w.patch_u16(14, all.length)
    if (returnGroups !== 0) {
      for (let bit = 0; bit < 4; bit++) {
        if ((returnGroups & (1 << bit)) === 0) continue
        const entry = compat.groups[bit] ?? group_compat_default()[bit]
        w.u8(entry.mask).u8(entry.realMods).u16(entry.vmods)
      }
    }
    for (let index = first; index < first + count; index++) {
      const interp = all[index]
      w.u32(interp.sym).u8(interp.mods).u8(interp.match).u8(interp.virtualMod).u8(interp.flags)
      w.bytes(interp.action)
    }
  })
}

const indicator_state_of = (state, maps, master = null) => {
  const snapshot = snapshot_for(state, master)
  const override = indicator_store(state, master).xkbIndicatorOverride
  let bits = 0
  maps.forEach((map, index) => {
    const mask = (map.realMods ?? map.mods ?? 0) & 0xff
    const derived = mask !== 0 && (snapshot.lockedMods & mask) === mask
    const forced = override !== undefined && (override.mask & (1 << index)) !== 0
      ? (override.value & (1 << index)) !== 0
      : derived
    if (forced) bits |= 1 << index
  })
  return bits
}

export const get_indicator_state = (ctx, request) => {
  const spec = request.remaining >= 2 ? request.u16() : 0
  if (request.remaining >= 2) request.u16()
  request.rest()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const maps = indicator_maps_of(ctx.state, master)
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.u32(indicator_state_of(ctx.state, maps, master))
  })
}

export const get_indicator_map = (ctx, request) => {
  const spec = request.u16()
  request.u16()
  const whichRequested = request.u32()
  request.rest()
  const master = master_for(ctx.state, spec)
  if (master === undefined) return bad_keyboard(ctx, spec)
  const maps = indicator_maps_of(ctx.state, master)
  const supported = (1 << maps.length) - 1
  const stored = indicator_store(ctx.state, master).xkbIndicators
  let which = whichRequested === 0 ? 0 : whichRequested & supported
  if (which === 0 && whichRequested !== 0) which = supported
  const selected = []
  for (let bit = 0; bit < maps.length; bit++) if ((which & (1 << bit)) !== 0) selected.push(bit)
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.length = 32
    w.patch_u32(8, which)
    w.patch_u32(12, indicator_state_of(ctx.state, maps, master))
    const set8 = (offset, value) => {
      const next = w.at(offset + 1)
      w.patch_u16(offset, w.little ? (value & 0xff) | (next << 8) : ((value & 0xff) << 8) | next)
    }
    set8(16, selected.length)
    selected.forEach((index, order) => {
      if (stored !== undefined && (stored.which & (1 << index)) !== 0) {
        const raw = stored.maps[popcount(stored.which & ((1 << index) - 1))] ?? stored.maps[order]
        if (raw !== undefined) {
          w.bytes(raw)
          return
        }
      }
      const map = maps[index]
      w.u8(map.flags).u8(map.whichGroups).u8(map.groups).u8(map.whichMods)
      w.u8(map.mods).u8(map.realMods).u16(map.vmods).u32(map.ctrls)
    })
  })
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

const normalize_indicator_name = (text) =>
  String(text ?? '').toLowerCase().replace(/[\s_-]+/g, '')

export const indicator_index = (state, atom, master = null) => {
  const name = normalize_indicator_name(state.atoms.name?.(atom) ?? '')
  if (name === '') return -1
  const maps = indicator_maps_of(state, master)
  return maps.findIndex((map) => normalize_indicator_name(map.name) === name)
}

export const get_named_indicator = (ctx, request) => {
  const header = read_fields(request, GET_NAMED_FIELDS)
  request.rest()
  const master = master_for(ctx.state, header.device)
  if (master === undefined) return bad_keyboard(ctx, header.device)
  const maps = indicator_maps_of(ctx.state, master)
  const index = indicator_index(ctx.state, header.indicator, master)
  const found = index >= 0
  const map = found ? maps[index] : { flags: 0, whichGroups: 0, groups: 0, whichMods: 0, mods: 0, realMods: 0, vmods: 0, ctrls: 0 }
  const bits = indicator_state_of(ctx.state, maps, master)
  return ctx.reply(xkb_device_id(ctx.state, master), (w) => {
    w.length = 32
    w.patch_u32(8, header.indicator)
    const set8 = (offset, value) => {
      const next = w.at(offset + 1)
      w.patch_u16(offset, w.little ? (value & 0xff) | (next << 8) : ((value & 0xff) << 8) | next)
    }
    set8(12, found ? 1 : 0)
    set8(13, found && (bits & (1 << index)) !== 0 ? 1 : 0)
    set8(14, found ? 1 : 0)
    set8(15, found ? index : 0)
    set8(16, map.flags)
    set8(17, map.whichGroups)
    set8(18, map.groups)
    set8(19, map.whichMods)
    set8(20, map.mods)
    set8(21, map.realMods)
    w.patch_u16(22, map.vmods)
    w.patch_u32(24, map.ctrls)
    set8(28, found ? 1 : 0)
    w.patch_u16(30, 0)
  })
}

