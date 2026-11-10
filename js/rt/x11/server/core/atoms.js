// core/atoms — interned atoms and the window property requests.

import { ATOM, CORE, ERROR, PROP_MODE } from '../protocol/opcodes.js'
import * as properties from '../properties.js'
import { notify_property } from '../events.js'
import { read_string } from './helpers.js'

const atom_exists = (state, atom) => atom === 0 || state.atoms.exists(atom)

const intern_atom = (ctx) => {
  const r = ctx.req.r
  const onlyIfExists = ctx.req.data !== 0
  const length = r.u16()
  r.pad(2)
  const name = read_string(r, length)
  const atom = ctx.atom(name, onlyIfExists)
  return ctx.reply(0, (w) => w.u32(atom))
}

const get_atom_name = (ctx) => {
  const atom = ctx.req.r.u32()
  const name = atom === 0 ? null : ctx.atom_name(atom)
  if (name === null) return ctx.error(ERROR.Atom, atom)
  const bytes = new TextEncoder().encode(name)
  return ctx.reply(0, (w) => {
    w.u16(bytes.length).pad(22).bytes(bytes)
    w.align()
  })
}

const change_property = (ctx) => {
  const { state, req } = ctx
  const r = req.r
  const mode = req.data
  const windowId = r.u32()
  const property = r.u32()
  const type = r.u32()
  const format = r.u8()
  r.pad(3)
  const length = r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  if (!atom_exists(state, property)) return ctx.error(ERROR.Atom, property)
  if (!atom_exists(state, type)) return ctx.error(ERROR.Atom, type)
  if (format !== 8 && format !== 16 && format !== 32) return ctx.error(ERROR.Value, format)
  if (mode > PROP_MODE.Append) return ctx.error(ERROR.Value, mode)
  const bytes = r.take(length * (format / 8))
  r.align()
  properties.change_property(state, window, property, type, format, bytes.slice(), mode)
  notify_property(state, window, property, state.time, type === 0)
  return null
}

const delete_property = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const windowId = r.u32()
  const property = r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  if (!atom_exists(state, property)) return ctx.error(ERROR.Atom, property)
  properties.delete_property(window, property)
  notify_property(state, window, property, state.time, true)
  return null
}

const get_property = (ctx) => {
  const { state, req } = ctx
  const r = req.r
  const remove = req.data !== 0
  const windowId = r.u32()
  const property = r.u32()
  const type = r.u32()
  const longOffset = r.u32()
  const longLength = r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  if (!atom_exists(state, property)) return ctx.error(ERROR.Atom, property)
  if (!atom_exists(state, type)) return ctx.error(ERROR.Atom, type)
  const record = properties.get_property(window, property)
  if (remove && record !== null) {
    properties.delete_property(window, property)
    notify_property(state, window, property, state.time, true)
  }
  const usable = record !== null && (type === ATOM.AnyPropertyType || record.type === type)
  if (!usable) return ctx.reply(0, (w) => w.u32(0).u32(0).u32(0).pad(12))
  const unit = record.format / 8
  const start = longOffset * 4
  const available = Math.max(0, record.data.length - start)
  const wanted = Math.min(available, longLength * 4)
  const length = Math.floor(wanted / unit)
  const data = record.data.subarray(start, start + length * unit)
  const after = record.data.length - (start + data.length)
  return ctx.reply(record.format, (w) => {
    w.u32(record.type).u32(after).u32(length).pad(12)
    w.bytes(data)
  })
}

const list_properties = (ctx) => {
  const id = ctx.req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const atoms = properties.list_properties(window)
  return ctx.reply(0, (w) => {
    w.u16(atoms.length).pad(22)
    for (const atom of atoms) w.u32(atom)
  })
}

const rotate_properties = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const id = r.u32()
  const count = r.u16()
  const delta = r.i16()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const atoms = []
  for (let i = 0; i < count; i++) {
    const atom = r.u32()
    if (!atom_exists(state, atom)) return ctx.error(ERROR.Atom, atom)
    atoms.push(atom)
  }
  properties.rotate_properties(window, atoms, delta)
  for (const atom of atoms) notify_property(state, window, atom, state.time, false)
  return null
}

export const ATOM_HANDLERS = {
  [CORE.InternAtom]: intern_atom,
  [CORE.GetAtomName]: get_atom_name,
  [CORE.ChangeProperty]: change_property,
  [CORE.DeleteProperty]: delete_property,
  [CORE.GetProperty]: get_property,
  [CORE.ListProperties]: list_properties,
  [CORE.RotateProperties]: rotate_properties,
}
