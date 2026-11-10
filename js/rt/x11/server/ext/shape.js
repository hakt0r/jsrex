// SHAPE 1.1 — bounding, clip and input shapes on windows.

import { SHAPE, SHAPE_KIND, SHAPE_OP } from 'rt:x11/server/protocol/shape.js'
import { rect, union, intersect, subtract, invert, translate } from 'rt:x11/server/regions.js'

const KINDS = ['bounding', 'clip', 'input']

export const extension = {
  name: 'SHAPE',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case SHAPE.QueryVersion: return query_version(ctx)
      case SHAPE.Rectangles: return rectangles(ctx, r)
      case SHAPE.Mask: return mask(ctx, r)
      case SHAPE.Combine: return combine(ctx, r)
      case SHAPE.Offset: return offset(ctx, r)
      case SHAPE.QueryExtents: return query_extents(ctx, r)
      case SHAPE.SelectInput: return select_input(ctx, r)
      case SHAPE.InputSelected: return input_selected(ctx, r)
      case SHAPE.GetRectangles: return get_rectangles(ctx, r)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx) => {
  const [major, minor] = ctx.extension.version
  return ctx.reply(0, (w) => { w.u16(major); w.u16(minor) })
}

const read_rect = (r) => rect(r.i16(), r.i16(), r.u16(), r.u16())

const read_rects = (r) => {
  const count = Math.floor(r.remaining / 8)
  const out = []
  for (let i = 0; i < count; i++) out.push(read_rect(r))
  return out
}

const write_rect = (w, box) => w.i16(box.x).i16(box.y).u16(box.width).u16(box.height)

const shapes_of = (window) => window.shapes ?? (window.shapes = { bounding: [], clip: [], input: [] })

const kind_name = (kind) => KINDS[kind] ?? 'bounding'

const window_rect = (window) => rect(0, 0, window.width, window.height)

const combined = (op, current, incoming, bounds) => {
  switch (op) {
    case SHAPE_OP.Set: return incoming
    case SHAPE_OP.Union: return union(current, incoming)
    case SHAPE_OP.Intersect: return intersect(current, incoming)
    case SHAPE_OP.Subtract: return subtract(current, incoming)
    case SHAPE_OP.Invert: return invert(incoming, bounds)
    default: return current
  }
}

const store = (window, kind, op, incoming) => {
  const name = kind_name(kind)
  shapes_of(window)[name] = combined(op, shapes_of(window)[name], incoming, window_rect(window))
}

const rectangles = (ctx, r) => {
  const op = r.u8()
  const kind = r.u8()
  r.u8()
  r.u8()
  const window = ctx.res(r.u32(), 'window')
  const x = r.i16()
  const y = r.i16()
  const rects = read_rects(r)
  if (window !== null) store(window, kind, op, translate(rects, x, y))
  return null
}

const mask = (ctx, r) => {
  const op = r.u8()
  const kind = r.u8()
  r.skip(2)
  const window = ctx.res(r.u32(), 'window')
  r.i16()
  r.i16()
  const source = ctx.res(r.u32(), 'drawable')
  if (window !== null) store(window, kind, op, [rect(0, 0, source?.width ?? window.width, source?.height ?? window.height)])
  return null
}

const combine = (ctx, r) => {
  const op = r.u8()
  const destination = r.u8()
  const source_kind = r.u8()
  r.u8()
  const window = ctx.res(r.u32(), 'window')
  const x = r.i16()
  const y = r.i16()
  const source_window = ctx.res(r.u32(), 'window')
  if (window === null) return null
  const source = source_window === null ? [] : translate(shapes_of(source_window)[kind_name(source_kind)] ?? [], x, y)
  store(window, destination, op, source)
  return null
}

const offset = (ctx, r) => {
  const kind = r.u8()
  r.skip(3)
  const window = ctx.res(r.u32(), 'window')
  const x = r.i16()
  const y = r.i16()
  if (window !== null) {
    const name = kind_name(kind)
    shapes_of(window)[name] = translate(shapes_of(window)[name] ?? [], x, y)
  }
  return null
}

const query_extents = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  const shapes = window === null ? {} : shapes_of(window)
  const bounding = shapes.bounding ?? []
  const clip = shapes.clip ?? []
  return ctx.reply(0, (w) => {
    w.u8(bounding.length > 0 ? 1 : 0).u8(clip.length > 0 ? 1 : 0).pad(2)
    write_rect(w, bounding[0] ?? window_rect(window ?? { width: 0, height: 0 }))
    write_rect(w, clip[0] ?? window_rect(window ?? { width: 0, height: 0 }))
  })
}

const select_input = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  const enabled = r.u8() !== 0
  r.skip(3)
  if (window !== null) {
    const table = window.shapeInput ?? (window.shapeInput = new Map())
    table.set(ctx.client.id, enabled)
  }
  return null
}

const input_selected = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  const enabled = window?.shapeInput?.get(ctx.client.id) ?? false
  return ctx.reply(0, (w) => w.u8(enabled ? 1 : 0).pad(3))
}

const get_rectangles = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  const kind = r.u8()
  r.skip(3)
  const rects = window === null ? [] : shapes_of(window)[kind_name(kind)] ?? []
  return ctx.reply(0, (w) => {
    w.u32(rects.length).pad(20)
    for (const box of rects) write_rect(w, box)
  })
}
