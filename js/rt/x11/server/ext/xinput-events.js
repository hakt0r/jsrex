// XInputExtension — the XI2 device, raw, grab and hierarchy event path.

import { XINPUT_EVENT } from 'rt:x11/server/protocol/xinput.js'
import { EVENT } from 'rt:x11/server/protocol/opcodes.js'
import { generic_event } from 'rt:x11/server/protocol/events.js'
import { fp1616, fp3232, has_event, mask_has } from './xinput-wire.js'
import { classes_of, write_classes } from './xinput-device.js'
import {
  chain_of, default_device, describe_event, device_event_body, enter_style_body, event_device, focus_body,
  focus_window, keyboard_mods, pair_of_event, pointer_window, raw_event_body,
} from './xinput-event-body.js'
import {
  attached_source_id, core_master, master_pointer_id, resolve_master,
} from '../input/masters.js'

const active_grab = (state, field, master = null) => {
  const pair = resolve_master(state, master)
  const grab = pair?.grabs?.[field] ?? state.input.grabs?.[field] ?? null
  if (grab === null || grab.client.closed === true) return null
  const window = state.resources.get(grab.window) ?? null
  return window?.type === 'window' ? { grab, window } : null
}

const grab_target = (state, event, focus) => {
  const pair = pair_of_event(state, event)
  const held = active_grab(state, event.type === 'key' ? 'keyboard' : 'pointer', pair)
  if (held === null) return null
  if (held.grab.ownerEvents === true && focus !== null && focus.owner === held.grab.client.id) return null
  return held.window
}

const xi_selected = (state, client, window, bit, device) => {
  const masks = state.xiSelections?.get(`${client.id}:${window.id}`)
  return masks !== undefined && has_event(masks, bit, device)
}

const raw_selected = (state, client, bit, device) => {
  for (const [key, masks] of state.xiSelections ?? []) {
    if (!key.startsWith(`${client.id}:`)) continue
    if (has_event(masks, bit, device)) return true
  }
  return false
}

const hierarchy_selected = (state, client, bit, contexts) => {
  for (const [key, masks] of state.xiSelections ?? []) {
    if (!key.startsWith(`${client.id}:`)) continue
    if (contexts.some((context) => has_event(masks, bit, context))) return true
  }
  return false
}

export const deliver_xi_focus = (state, window, focused, detail, mode, master = null) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const bit = focused ? XINPUT_EVENT.FocusIn : XINPUT_EVENT.FocusOut
  const eventType = bit
  const pair = master === null || master === undefined ? core_master(state) : resolve_master(state, master)
  const mods = keyboard_mods(state, pair)
  const device = default_device(state, pair, true)
  for (const client of state.clients) {
    if (client.closed || !xi_selected(state, client, window, bit, device)) continue
    const body = focus_body(state, window, mods, {
      detail, mode, focused, deviceid: device.deviceid, sourceid: device.sourceid,
    }, pair)
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType, body }, client.little))
  }
}

const dispatch_xi = (state, target, bit, eventType, format, device, mods) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const chain = chain_of(state, target)
  for (const client of state.clients) {
    if (client.closed) continue
    for (const window of chain) {
      if (!xi_selected(state, client, window, bit, device)) continue
      client.out.push(generic_event(client.sequence & 0xffff,
        { extension: entry.major, eventType, body: format(window, mods) }, client.little))
      break
    }
  }
}

export const deliver_xi_crossings = (state, plan, { time = state.time, master = null, grab = null } = {}) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const pair = resolve_master(state, master) ?? core_master(state)
  const mods = keyboard_mods(state, pair)
  const device = default_device(state, pair, false)
  for (const crossing of plan) {
    const enter = crossing.type === EVENT.EnterNotify
    const bit = enter ? XINPUT_EVENT.Enter : XINPUT_EVENT.Leave
    const eventType = bit
    const body = enter_style_body(state, crossing.window, mods, {
      deviceid: device.deviceid,
      sourceid: device.sourceid,
      mode: crossing.mode,
      detail: crossing.detail,
      focus: crossing.focus,
      child: crossing.child,
      rootX: crossing.rootX,
      rootY: crossing.rootY,
      eventX: crossing.eventX,
      eventY: crossing.eventY,
      time,
    }, pair)
    if (grab !== null && grab.source === 'xi2') {
      if (!mask_has(grab.xiMask, bit) || grab.client?.closed === true) continue
      grab.client.out.push(generic_event(grab.client.sequence & 0xffff,
        { extension: entry.major, eventType, body }, grab.client.little))
      continue
    }
    for (const client of state.clients) {
      if (client.closed || !xi_selected(state, client, crossing.window, bit, device)) continue
      client.out.push(generic_event(client.sequence & 0xffff,
        { extension: entry.major, eventType, body }, client.little))
    }
  }
}

export const deliver_xi2 = (state, event) => {
  const entry = state.byName?.get('XInputExtension')
  const selections = state.xiSelections
  const kind = describe_event(event)
  if (entry === undefined || selections === undefined || kind === null) return
  const pair = pair_of_event(state, event)
  const focus = event.type === 'key' ? focus_window(state, pair) : pointer_window(state, pair)
  const target = grab_target(state, event, focus) ?? focus
  const device = event_device(state, event)
  const mods = keyboard_mods(state, pair)
  dispatch_xi(state, target, kind.bit, kind.type, (window, _mods) => device_event_body(state, event, window, mods), device, mods)
  for (const client of state.clients) {
    if (client.closed) continue
    if (raw_selected(state, client, kind.raw, device)) {
      client.out.push(generic_event(client.sequence & 0xffff,
        { extension: entry.major, eventType: kind.rawType, body: raw_event_body(state, event) }, client.little))
    }
  }
}

const grab_bit_for = (event) => {
  if (event.type === 'key') return event.pressed ? XINPUT_EVENT.KeyPress : XINPUT_EVENT.KeyRelease
  if (event.type === 'button') return event.pressed ? XINPUT_EVENT.ButtonPress : XINPUT_EVENT.ButtonRelease
  return XINPUT_EVENT.Motion
}

export const deliver_xi_grab = (state, grab, event) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined || grab.client?.closed === true) return
  const bit = grab_bit_for(event)
  if (Array.isArray(grab.xiMask) && grab.xiMask.length > 0 && !mask_has(grab.xiMask, bit)) return
  const window = state.resources.get(grab.window) ?? null
  if (window?.type !== 'window') return
  const device = event_device(state, event)
  const pair = pair_of_event(state, { ...event, deviceid: device.deviceid })
  const mods = keyboard_mods(state, pair)
  const body = device_event_body(state, { ...event, deviceid: device.deviceid, sourceid: device.sourceid }, window, mods)
  grab.client.out.push(generic_event(grab.client.sequence & 0xffff,
    { extension: entry.major, eventType: bit, body }, grab.client.little))
}

const xi_selected_id = (state, client, id, bit, device) => {
  const masks = state.xiSelections?.get(`${client.id}:${id}`)
  return masks !== undefined && has_event(masks, bit, device)
}

export const deliver_xi_barrier = (state, master, fields) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const pair = resolve_master(state, master) ?? core_master(state)
  const hit = fields.type === 'hit'
  const bit = hit ? XINPUT_EVENT.BarrierHit : XINPUT_EVENT.BarrierLeave
  const device = {
    deviceid: fields.deviceid ?? master_pointer_id(state, pair),
    sourceid: fields.sourceid ?? attached_source_id(state, pair, 'pointer'),
    master: true,
  }
  const body = (w) => {
    w.patch_u16(10, device.deviceid)
    w.patch_u32(12, fields.time ?? state.time)
    w.patch_u32(16, fields.eventid ?? 0)
    w.patch_u32(20, fields.root ?? state.screen.root)
    w.patch_u32(24, fields.window ?? state.screen.root)
    w.patch_u32(28, fields.barrier ?? 0)
    w.u32(0).u32(fields.flags ?? 0).u16(device.sourceid).i16(0)
    fp1616(w, fields.rootX ?? 0)
    fp1616(w, fields.rootY ?? 0)
    fp3232(w, fields.dx ?? 0)
    fp3232(w, fields.dy ?? 0)
  }
  for (const client of state.clients) {
    if (client.closed) continue
    const selected = xi_selected_id(state, client, fields.window ?? state.screen.root, bit, device) ||
      xi_selected_id(state, client, fields.root ?? state.screen.root, bit, device)
    if (!selected) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType: bit, body }, client.little))
  }
}

const info_fields = (info) => ({
  deviceid: info.deviceid,
  attachment: info.attachment ?? 0,
  use: info.use ?? 0,
  enabled: info.enabled === false ? 0 : 1,
  flags: info.flags ?? 0,
})

export const deliver_xi_hierarchy = (state, flags, infos = []) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const contexts = [{ deviceid: 0, sourceid: 0, master: true }]
  for (const info of infos) {
    contexts.push({ deviceid: info.deviceid, sourceid: undefined, master: true })
    if ((info.attachment ?? 0) !== 0) contexts.push({ deviceid: info.attachment, sourceid: undefined, master: true })
  }
  const body = (w) => {
    w.patch_u16(10, 0)
    w.patch_u32(12, state.time >>> 0)
    w.patch_u32(16, flags)
    w.patch_u16(20, infos.length)
    w.patch_u16(22, 0)
    for (const info of infos) {
      const fields = info_fields(info)
      w.u16(fields.deviceid).u16(fields.attachment).u8(fields.use).u8(fields.enabled).u16(0).u32(fields.flags)
    }
  }
  for (const client of state.clients) {
    if (client.closed || !hierarchy_selected(state, client, XINPUT_EVENT.HierarchyChanged, contexts)) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType: XINPUT_EVENT.HierarchyChanged, body }, client.little))
  }
}

export const deliver_xi_device_changed = (state, device, masterId) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const classes = classes_of(state, device)
  const context = { deviceid: masterId, sourceid: device.id, master: true }
  const body = (w) => {
    w.patch_u16(10, masterId)
    w.patch_u32(12, state.time >>> 0)
    w.patch_u16(16, classes.length)
    w.patch_u16(18, device.id)
    w.patch_u32(20, 2)
    write_classes(w, state, device)
  }
  for (const client of state.clients) {
    if (client.closed || !hierarchy_selected(state, client, XINPUT_EVENT.DeviceChanged, [context])) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType: XINPUT_EVENT.DeviceChanged, body }, client.little))
  }
}

export const deliver_xi_property = (state, device, property, what) => {
  const entry = state.byName?.get('XInputExtension')
  if (entry === undefined) return
  const contexts = [{ deviceid: device.id, sourceid: device.id, master: true }]
  if (device.attachment !== undefined && device.attachment !== 0) {
    contexts.push({ deviceid: device.attachment, sourceid: device.id, master: true })
  }
  const body = (w) => {
    w.patch_u16(10, device.id)
    w.patch_u32(12, state.time >>> 0)
    w.patch_u32(16, property)
    w.patch_u32(20, what)
  }
  for (const client of state.clients) {
    if (client.closed || !hierarchy_selected(state, client, XINPUT_EVENT.PropertyEvent, contexts)) continue
    client.out.push(generic_event(client.sequence & 0xffff,
      { extension: entry.major, eventType: XINPUT_EVENT.PropertyEvent, body }, client.little))
  }
}
