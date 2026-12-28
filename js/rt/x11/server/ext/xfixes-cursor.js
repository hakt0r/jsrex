// XFIXES cursor image replies — the active sprite as premultiplied ARGB.

import { ERROR } from '../protocol/opcodes.js'
import { refresh_cursor } from '../core/cursor.js'
import { masters_of } from '../input/masters.js'

const argb_pixel = (pixels, offset) => {
  const b = pixels[offset] ?? 0
  const g = pixels[offset + 1] ?? 0
  const r = pixels[offset + 2] ?? 0
  const a = pixels[offset + 3] ?? 0
  const scale = (value) => Math.floor((a * value) / 255)
  return ((a << 24) | (scale(r) << 16) | (scale(g) << 8) | scale(b)) >>> 0
}

const cursor_serial = (state) => {
  const cursor = state.cursor ?? null
  const pixels = state.cursorPixels ?? null
  if (cursor === null && pixels === null) return 0
  const mark = state.cursorSerialMark
  if (mark !== undefined && mark.cursor === cursor && mark.pixels === pixels) return state.cursorSerial ?? 0
  state.cursorSerial = (state.cursorSerial ?? 0) + 1
  state.cursorSerialMark = { cursor, pixels }
  return state.cursorSerial
}

const cursor_image = (state) => {
  const cursor = state.cursor ?? {}
  const pointer = state.input?.pointer ?? {}
  return {
    x: Math.round(pointer.x ?? 0),
    y: Math.round(pointer.y ?? 0),
    width: cursor.width ?? 0,
    height: cursor.height ?? 0,
    xhot: cursor.hotspotX ?? state.cursorHot?.x ?? 0,
    yhot: cursor.hotspotY ?? state.cursorHot?.y ?? 0,
    serial: cursor_serial(state),
    pixels: state.cursorPixels ?? null,
  }
}

const write_cursor_header = (w, info) =>
  w.i16(info.x).i16(info.y).u16(info.width).u16(info.height).u16(info.xhot).u16(info.yhot).u32(info.serial)

const write_cursor_image = (w, info) => {
  const count = info.width * info.height
  for (let index = 0; index < count; index++) {
    w.u32(info.pixels === null ? 0 : argb_pixel(info.pixels, index * 4))
  }
  return w
}

export const get_cursor_image = (ctx) => {
  const info = cursor_image(ctx.state)
  return ctx.reply(0, (w) => {
    write_cursor_header(w, info).pad(8)
    write_cursor_image(w, info)
  })
}

export const get_cursor_image_name = (ctx, name) => {
  const info = cursor_image(ctx.state)
  return ctx.reply(0, (w) => {
    write_cursor_header(w, info).u32(ctx.atom(name)).u16(name.length).pad(2)
    write_cursor_image(w, info)
    w.string8(name).align()
  })
}

const cursor_names = (state) => state.cursorNames ?? (state.cursorNames = new Map())

const name_of = (state, id) => {
  const names = cursor_names(state)
  if (names.has(id)) return names.get(id)
  return state.resources.get(id)?.name
}

const set_name_of = (state, id, name) => {
  const record = state.resources.get(id)
  if (name === undefined) {
    cursor_names(state).delete(id)
    if (record !== undefined) delete record.name
    return null
  }
  cursor_names(state).set(id, name)
  if (record !== undefined) record.name = name
  return null
}

export const active_cursor_name = (state) => {
  const id = state.cursor?.sourceId ?? state.cursor?.id
  const named = id === undefined ? undefined : name_of(state, id)
  return named ?? state.cursor?.name ?? ''
}

const read_name = (r) => {
  const length = r.u16()
  r.skip(2)
  const name = r.string8(length)
  r.align()
  return name
}

export const set_cursor_name = (ctx, r) => {
  const id = r.u32()
  if (ctx.res(id, 'cursor') === null) return ctx.error(ERROR.Cursor, id)
  set_name_of(ctx.state, id, read_name(r))
  return null
}

export const get_cursor_name = (ctx, r) => {
  const id = r.u32()
  if (ctx.res(id, 'cursor') === null) return ctx.error(ERROR.Cursor, id)
  const name = name_of(ctx.state, id) ?? ''
  return ctx.reply(0, (w) => {
    w.u32(ctx.atom(name))
    w.u16(name.length)
    w.pad(18)
    w.string8(name)
  })
}

const copy_record = (target, source) => {
  const identity = { id: target.id, owner: target.owner }
  const copy = { ...source, ...identity, type: 'cursor' }
  for (const key of Object.keys(target)) delete target[key]
  Object.assign(target, copy)
  return target
}

const refresh_selected = (state, id) => {
  const masters = masters_of(state)
  if (!(masters instanceof Map) || masters.size === 0) {
    if (state.pointerCursor === id || state.cursor?.sourceId === id) refresh_cursor(state, id)
    return
  }
  const core_id = state.input?.core?.pointer ?? 2
  for (const pair of masters.values()) {
    const selected = pair.pointerId === core_id
      ? state.pointerCursor === id || state.cursor?.sourceId === id || pair.cursor.resourceId === id
      : pair.cursor.resourceId === id || pair.cursor.image?.sourceId === id
    if (selected) refresh_cursor(state, id, pair)
  }
}

const replace_cursor = (state, source, target) => {
  copy_record(target, source)
  target.version = (target.version ?? 0) + 1
  set_name_of(state, target.id, name_of(state, source.id))
  refresh_selected(state, target.id)
  return null
}

export const change_cursor = (ctx, r) => {
  const source = r.u32()
  const target = r.u32()
  const source_record = ctx.res(source, 'cursor')
  if (source_record === null) return ctx.error(ERROR.Cursor, source)
  const target_record = ctx.res(target, 'cursor')
  if (target_record === null) return ctx.error(ERROR.Cursor, target)
  if (source_record !== target_record) replace_cursor(ctx.state, source_record, target_record)
  return null
}

export const change_cursor_by_name = (ctx, r) => {
  const source = r.u32()
  const name = read_name(r)
  const source_record = ctx.res(source, 'cursor')
  if (source_record === null) return ctx.error(ERROR.Cursor, source)
  const targets = [...ctx.state.resources.values()]
    .filter((record) => record.type === 'cursor' && record !== source_record && name_of(ctx.state, record.id) === name)
  for (const target of targets) replace_cursor(ctx.state, source_record, target)
  return null
}
