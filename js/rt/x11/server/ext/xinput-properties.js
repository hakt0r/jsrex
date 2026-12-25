// XInputExtension — XI2 device properties, selections and legacy aliases.

import { XINPUT, XINPUT_ERROR, XINPUT_PROPERTY_FLAG } from 'rt:x11/server/protocol/xinput.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { deliver_xi_property } from './xinput-events.js'

const BAD_DEVICE = XINPUT_ERROR.BadDevice
const bad_device = (ctx, id) => ctx.error(ctx.extension.firstError + BAD_DEVICE, id)
const encoder = new TextEncoder()
const LEGACY = Object.freeze({
  ListDeviceProperties: 36,
  ChangeDeviceProperty: 37,
  DeleteDeviceProperty: 38,
  GetDeviceProperty: 39,
})

const input_of = (state) => state.hooks.ext?.input ?? {}
const device_by_id = (state, id) => input_of(state).device_by_id?.(state, id) ?? null

export { LEGACY }

const read_mask = (r) => {
  const deviceid = r.u16()
  const length = r.u16()
  const words = new Uint32Array(length)
  for (let i = 0; i < length; i++) words[i] = r.u32()
  return { deviceid, words }
}

const set_mask = (masks, { deviceid, words }) => {
  if (words.length === 0) masks.delete(deviceid)
  else masks.set(deviceid, words)
}

const valid_device = (state, id) => id === 0 || id === 1 || device_by_id(state, id) !== null

// XISelectEvents replaces the mask of each listed device, not the client's
// whole selection: GTK4 selects button events on the master devices and
// device/hierarchy changes on all devices in two separate requests, and both
// must survive.
export const select_events = (ctx, r) => {
  const window = r.u32()
  const count = r.u16()
  r.pad(2)
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  if (count === 0) return ctx.error(ERROR.Value)
  const entries = []
  for (let i = 0; i < count; i++) entries.push(read_mask(r))
  for (const entry of entries) if (!valid_device(ctx.state, entry.deviceid)) return bad_device(ctx, entry.deviceid)
  const selections = ctx.state.xiSelections ?? (ctx.state.xiSelections = new Map())
  const key = `${ctx.client.id}:${window}`
  const masks = selections.get(key) ?? new Map()
  for (const entry of entries) set_mask(masks, entry)
  if (masks.size === 0) selections.delete(key)
  else selections.set(key, masks)
  return null
}

const seed_properties = (state, device) => {
  const properties = new Map()
  const string_type = state.atoms.intern('STRING')
  const integer_type = state.atoms.intern('INTEGER')
  if (device.name) {
    properties.set(state.atoms.intern('Device Name'), {
      type: string_type, format: 8, mode: 0, data: encoder.encode(device.name),
    })
  }
  if (device.node) {
    properties.set(state.atoms.intern('Device Node'), {
      type: string_type, format: 8, mode: 0, data: encoder.encode(device.node),
    })
  }
  properties.set(state.atoms.intern('Device Enabled'), {
    type: integer_type, format: 8, mode: 0, data: Uint8Array.of(device.enabled === false ? 0 : 1),
  })
  return properties
}

const properties_of = (state, device) => {
  if (device.properties === undefined || device.properties === null) device.properties = seed_properties(state, device)
  return device.properties
}

export const list_properties = (ctx, r) => {
  const deviceid = r.u16()
  r.pad(2)
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  const atoms = [...properties_of(ctx.state, device).keys()]
  return ctx.reply(XINPUT.XIListProperties, (w) => {
    w.u16(atoms.length).pad(22)
    for (const atom of atoms) w.u32(atom)
  })
}

const read_change = (r) => {
  const deviceid = r.u16()
  const mode = r.u8()
  const format = r.u8()
  const property = r.u32()
  const type = r.u32()
  const numItems = r.u32()
  const data = r.take(Math.ceil((numItems * format) / 8))
  r.align()
  return { deviceid, mode, format, property, type, data }
}

const apply_change = (state, device, change) => {
  const store = properties_of(state, device)
  const existed = store.has(change.property)
  if (change.type === 0) {
    if (!existed) return
    store.delete(change.property)
    deliver_xi_property(state, device, change.property, XINPUT_PROPERTY_FLAG.Deleted)
    return
  }
  store.set(change.property, { type: change.type, format: change.format, mode: change.mode, data: new Uint8Array(change.data) })
  if (state.atoms.name(change.property) === 'Device Enabled') device.enabled = change.data.length > 0 && change.data[0] !== 0
  const what = existed ? XINPUT_PROPERTY_FLAG.Modified : XINPUT_PROPERTY_FLAG.Created
  deliver_xi_property(state, device, change.property, what)
}

export const change_property = (ctx, r) => {
  const change = read_change(r)
  const device = device_by_id(ctx.state, change.deviceid)
  if (device === null) return bad_device(ctx, change.deviceid)
  apply_change(ctx.state, device, change)
  return null
}

export const delete_property = (ctx, r) => {
  const deviceid = r.u16()
  r.pad(2)
  const property = r.u32()
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  apply_change(ctx.state, device, { property, type: 0, format: 0, mode: 0, data: new Uint8Array(0) })
  return null
}

const property_slice = (value, offset, length) => {
  const data = value?.data ?? new Uint8Array(0)
  const unit = Math.max(1, (value?.format ?? 8) / 8)
  const start = Math.min(data.length, offset * unit)
  const end = length === 0 ? data.length : Math.min(data.length, start + length * unit)
  return { data, unit, slice: data.subarray(start, end), after: Math.max(0, data.length - end) }
}

const write_property = (w, value, offset, length) => {
  const { unit, slice, after } = property_slice(value, offset, length)
  w.u32(value?.type ?? 0).u32(after).u32(slice.length / unit)
  w.u8(value?.format ?? 0).u8(0).u16(0).u32(0).u32(0)
  w.bytes(slice)
}

const read_query = (r) => {
  const deviceid = r.u16()
  r.skip(2)
  const property = r.u32()
  r.u32()
  const offset = r.u32()
  const length = r.u32()
  return { deviceid, property, offset, length }
}

export const get_property = (ctx, r) => {
  const query = read_query(r)
  const device = device_by_id(ctx.state, query.deviceid)
  if (device === null) return bad_device(ctx, query.deviceid)
  const value = properties_of(ctx.state, device).get(query.property) ?? null
  return ctx.reply(XINPUT.XIGetProperty, (w) => write_property(w, value, query.offset, query.length))
}

export const legacy_list_properties = (ctx, r) => {
  const deviceid = r.u8()
  r.pad(3)
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  const atoms = [...properties_of(ctx.state, device).keys()]
  return ctx.reply(LEGACY.ListDeviceProperties, (w) => {
    w.u16(atoms.length).pad(22)
    for (const atom of atoms) w.u32(atom)
  })
}

export const legacy_change_property = (ctx, r) => {
  const property = r.u32()
  const type = r.u32()
  const deviceid = r.u8()
  const format = r.u8()
  const mode = r.u8()
  r.pad(1)
  const numItems = r.u32()
  const data = r.take(Math.ceil((numItems * format) / 8))
  r.align()
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  apply_change(ctx.state, device, { property, type, format, mode, data })
  return null
}

export const legacy_delete_property = (ctx, r) => {
  const property = r.u32()
  const deviceid = r.u8()
  r.pad(3)
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  apply_change(ctx.state, device, { property, type: 0, format: 0, mode: 0, data: new Uint8Array(0) })
  return null
}

export const legacy_get_property = (ctx, r) => {
  const property = r.u32()
  r.u32()
  const offset = r.u32()
  const length = r.u32()
  const deviceid = r.u8()
  const remove = r.u8()
  r.pad(2)
  const device = device_by_id(ctx.state, deviceid)
  if (device === null) return bad_device(ctx, deviceid)
  const value = properties_of(ctx.state, device).get(property) ?? null
  if (remove === 1 && value !== null) apply_change(ctx.state, device, { property, type: 0, format: 0, mode: 0, data: new Uint8Array(0) })
  return ctx.reply(LEGACY.GetDeviceProperty, (w) => {
    const { unit, slice, after } = property_slice(value, offset, length)
    w.u32(value?.type ?? 0).u32(after).u32(slice.length / unit)
    w.u8(value?.format ?? 0).u8(deviceid).pad(10)
    w.bytes(slice)
  })
}

export const get_selected_events = (ctx, r) => {
  const window = r.u32()
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  const masks = (ctx.state.xiSelections ?? new Map()).get(`${ctx.client.id}:${window}`) ?? new Map()
  return ctx.reply(XINPUT.XIGetSelectedEvents, (w) => {
    w.u16(masks.size).pad(22)
    for (const [deviceid, words] of [...masks].sort(([left], [right]) => left - right)) {
      w.u16(deviceid).u16(words.length)
      for (const word of words) w.u32(word)
    }
  })
}
