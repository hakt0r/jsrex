// XFIXES 6.0 — regions, selection/cursor notification and pointer barriers.

import { XFIXES, XFIXES_ERROR } from 'rt:x11/server/protocol/xfixes.js'
import { extents, translate, union, intersect, subtract, invert, rect } from 'rt:x11/server/regions.js'

const BAD_ID_CHOICE = 14
const SHAPE_KINDS = ['bounding', 'clip', 'input']

export const extension = {
  name: 'XFIXES',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case XFIXES.QueryVersion: return query_version(ctx)
      case XFIXES.ChangeSaveSet: return change_save_set(ctx, r)
      case XFIXES.SelectSelectionInput: return select_selection(ctx, r)
      case XFIXES.SelectCursorInput: return select_cursor(ctx, r)
      case XFIXES.GetCursorImage: return get_cursor_image(ctx, r)
      case XFIXES.CreateRegion: return create_from_list(ctx, r)
      case XFIXES.CreateRegionFromBitmap: return create_from_drawable(ctx, r, 'pixmap')
      case XFIXES.CreateRegionFromWindow: return create_from_drawable(ctx, r, 'window')
      case XFIXES.CreateRegionFromGC: return create_from_drawable(ctx, r, 'gc')
      case XFIXES.CreateRegionFromPicture: return create_from_drawable(ctx, r, 'picture')
      case XFIXES.DestroyRegion: return destroy_region(ctx, r)
      case XFIXES.SetRegion: return set_region(ctx, r)
      case XFIXES.CopyRegion: return copy_region(ctx, r)
      case XFIXES.UnionRegion: return combine_region(ctx, r, (a, b) => union(a, b))
      case XFIXES.IntersectRegion: return combine_region(ctx, r, (a, b) => intersect(a, b))
      case XFIXES.SubtractRegion: return combine_region(ctx, r, (a, b) => subtract(a, b))
      case XFIXES.InvertRegion: return invert_region(ctx, r)
      case XFIXES.TranslateRegion: return translate_region(ctx, r)
      case XFIXES.RegionExtents: return region_extents(ctx, r)
      case XFIXES.FetchRegion: return fetch_region(ctx, r)
      case XFIXES.SetGCClipRegion: return set_gc_clip(ctx, r)
      case XFIXES.SetWindowShapeRegion: return set_window_shape(ctx, r)
      case XFIXES.SetPictureClipRegion: return set_picture_clip(ctx, r)
      case XFIXES.SetCursorName: return set_cursor_name(ctx, r)
      case XFIXES.GetCursorName: return get_cursor_name(ctx, r)
      case XFIXES.GetCursorImageAndName: return get_cursor_image_name(ctx, r)
      case XFIXES.ChangeCursor: return change_cursor(ctx, r)
      case XFIXES.ChangeCursorByName: return change_cursor_by_name(ctx, r)
      case XFIXES.ExpandRegion: return expand_region(ctx, r)
      case XFIXES.HideCursor: return call_backend(ctx, 'hide_cursor')
      case XFIXES.ShowCursor: return call_backend(ctx, 'show_cursor')
      case XFIXES.CreatePointerBarrier: return create_barrier(ctx, r)
      case XFIXES.DestroyPointerBarrier: return destroy_barrier(ctx, r)
      case XFIXES.SetClientDisconnectMode: return set_disconnect_mode(ctx, r)
      case XFIXES.GetClientDisconnectMode: return get_disconnect_mode(ctx)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx) => {
  const [major, minor] = ctx.extension.version
  const client_major = ctx.req.r.u32()
  const client_minor = ctx.req.r.u32()
  const chosen = client_major === major ? Math.min(client_minor, minor) : minor
  return ctx.reply(0, (w) => { w.u32(major); w.u32(chosen) })
}

const read_rect = (r) => rect(r.i16(), r.i16(), r.u16(), r.u16())

const read_rects = (r) => {
  const count = Math.floor(r.remaining / 8)
  const out = []
  for (let i = 0; i < count; i++) out.push(read_rect(r))
  return out
}

const write_rect = (w, box) => w.i16(box.x).i16(box.y).u16(box.width).u16(box.height)

const write_extents = (w, box) => {
  const box2 = box ?? rect(0, 0, 0, 0)
  w.i16(box2.x).i16(box2.y).u16(box2.width).u16(box2.height)
}

const create_region = (ctx, id, rectangles) => {
  if (id === 0 || ctx.state.resources.has(id)) return ctx.error(BAD_ID_CHOICE, id)
  ctx.state.resources.set(id, { type: 'region', id, owner: ctx.client.id, rectangles })
  return null
}

const region_of = (ctx, id) => ctx.res(id, 'region')

const bounds_of = (record) => rect(record?.x ?? 0, record?.y ?? 0, record?.width ?? 0, record?.height ?? 0)

const create_from_list = (ctx, r) => create_region(ctx, r.u32(), read_rects(r))

const create_from_drawable = (ctx, r, type) => {
  const id = r.u32()
  const drawable = ctx.res(r.u32(), type)
  return create_region(ctx, id, [bounds_of(drawable)])
}

const destroy_region = (ctx, r) => {
  const id = r.u32()
  if (!ctx.state.resources.has(id)) return ctx.error(XFIXES_ERROR.BadRegion, id)
  ctx.state.resources.delete(id)
  return null
}

const set_region = (ctx, r) => {
  const id = r.u32()
  const target = region_of(ctx, id)
  if (target === null) return ctx.error(XFIXES_ERROR.BadRegion, id)
  target.rectangles = read_rects(r)
  return null
}

const copy_region = (ctx, r) => {
  const source = region_of(ctx, r.u32())
  const id = r.u32()
  const target = region_of(ctx, id)
  if (source === null || target === null) return ctx.error(XFIXES_ERROR.BadRegion, id)
  target.rectangles = [...source.rectangles]
  return null
}

const combine_region = (ctx, r, op) => {
  const left = region_of(ctx, r.u32())
  const right = region_of(ctx, r.u32())
  const id = r.u32()
  const target = region_of(ctx, id)
  if (left === null || right === null || target === null) return ctx.error(XFIXES_ERROR.BadRegion, id)
  target.rectangles = op(left.rectangles, right.rectangles)
  return null
}

const invert_region = (ctx, r) => {
  const source = region_of(ctx, r.u32())
  const bounds = read_rect(r)
  const id = r.u32()
  const target = region_of(ctx, id)
  if (source === null || target === null) return ctx.error(XFIXES_ERROR.BadRegion, id)
  target.rectangles = invert(source.rectangles, bounds)
  return null
}

const translate_region = (ctx, r) => {
  const id = r.u32()
  const target = region_of(ctx, id)
  const dx = r.i16()
  const dy = r.i16()
  if (target === null) return ctx.error(XFIXES_ERROR.BadRegion, id)
  target.rectangles = translate(target.rectangles, dx, dy)
  return null
}

const region_extents = (ctx, r) => {
  const source_id = r.u32()
  const id = r.u32()
  const source = region_of(ctx, source_id)
  const target = region_of(ctx, id)
  if (source === null) return ctx.error(XFIXES_ERROR.BadRegion, source_id)
  if (target === null) return ctx.error(XFIXES_ERROR.BadRegion, id)
  const box = extents(source.rectangles)
  target.rectangles = box === null ? [] : [box]
  return null
}

const fetch_region = (ctx, r) => {
  const target = region_of(ctx, r.u32())
  const rects = target?.rectangles ?? []
  return ctx.reply(0, (w) => {
    write_extents(w, extents(rects))
    w.pad(16)
    for (const box of rects) write_rect(w, box)
  })
}

const expanded = (box, { left, right, top, bottom }) =>
  rect(box.x - left, box.y - top, box.width + left + right, box.height + top + bottom)

const read_expand = (r) => ({ left: r.u16(), right: r.u16(), top: r.u16(), bottom: r.u16() })

const expand_region = (ctx, r) => {
  const source = region_of(ctx, r.u32())
  const id = r.u32()
  const target = region_of(ctx, id)
  const grow = read_expand(r)
  if (source === null || target === null) return ctx.error(XFIXES_ERROR.BadRegion, id)
  target.rectangles = source.rectangles.map((box) => expanded(box, grow))
  return null
}

const shapes_of = (window) => window.shapes ?? (window.shapes = { bounding: [], clip: [], input: [] })

const kind_name = (kind) => SHAPE_KINDS[kind] ?? 'bounding'

const set_window_shape = (ctx, r) => {
  const window = ctx.res(r.u32(), 'window')
  const kind = r.u8()
  r.skip(3)
  const x = r.i16()
  const y = r.i16()
  const region = region_of(ctx, r.u32())
  if (window === null) return null
  const rects = region?.rectangles ?? []
  shapes_of(window)[kind_name(kind)] = translate(rects, x, y)
  return null
}

const clip_for = (ctx, r, type) => {
  const target = ctx.res(r.u32(), type)
  const region = region_of(ctx, r.u32())
  const xOrigin = r.i16()
  const yOrigin = r.i16()
  if (target !== null) target.clip = { xOrigin, yOrigin, rectangles: region?.rectangles ?? [] }
  return null
}

const set_gc_clip = (ctx, r) => clip_for(ctx, r, 'gc')

const set_picture_clip = (ctx, r) => clip_for(ctx, r, 'picture')

const selection_table = (state) => state.xfixesSelections ?? (state.xfixesSelections = new Map())

const select_selection = (ctx, r) => {
  const window = r.u32()
  const selection = r.u32()
  const mask = r.u32()
  const table = selection_table(ctx.state)
  table.set(`${ctx.client.id}:${window}:${selection}`, { client: ctx.client.id, window, selection, mask })
  return null
}


const select_cursor = (ctx, r) => {
  const window = r.u32()
  const mask = r.u32()
  ctx.state.xfixesCursorSelections = { client: ctx.client.id, window, mask }
  return null
}

const cursor_names = (state) => state.cursorNames ?? (state.cursorNames = new Map())

const read_name = (r) => {
  const length = r.u16()
  r.skip(2)
  const name = r.string8(length)
  r.align()
  return name
}

const set_cursor_name = (ctx, r) => {
  const cursor = r.u32()
  cursor_names(ctx.state).set(cursor, read_name(r))
  return null
}

const get_cursor_name = (ctx, r) => {
  const cursor = r.u32()
  const name = cursor_names(ctx.state).get(cursor) ?? ''
  return ctx.reply(0, (w) => {
    w.u32(ctx.atom(name))
    w.u16(name.length)
    w.pad(18)
    w.string8(name)
  })
}

const get_cursor_image = (ctx, r) => {
  r.u32()
  return ctx.reply(0, (w) => w.pad(24))
}

const get_cursor_image_name = (ctx, r) => {
  const cursor = r.u32()
  const name = cursor_names(ctx.state).get(cursor) ?? ''
  return ctx.reply(0, (w) => {
    w.i16(0).i16(0).u16(0).u16(0).u16(0).u16(0)
    w.u32(0).u32(ctx.atom(name))
    w.u16(name.length)
    w.pad(2)
    w.string8(name)
  })
}

const change_cursor = (ctx, r) => {
  const source = r.u32()
  const target = r.u32()
  if (cursor_names(ctx.state).has(source)) cursor_names(ctx.state).set(target, cursor_names(ctx.state).get(source))
  return null
}

const change_cursor_by_name = (ctx, r) => {
  const cursor = r.u32()
  cursor_names(ctx.state).set(cursor, read_name(r))
  return null
}

const cursor_hooks = (state) => state.hooks.cursor ?? {}

const call_backend = (ctx, method) => {
  const fn = cursor_hooks(ctx.state)[method]
  if (typeof fn === 'function') fn(ctx.state)
  return null
}

const create_barrier = (ctx, r) => {
  const id = r.u32()
  ctx.state.pointerBarriers ??= new Set()
  ctx.state.pointerBarriers.add(id)
  r.rest()
  return null
}

const destroy_barrier = (ctx, r) => {
  const id = r.u32()
  ctx.state.pointerBarriers?.delete(id)
  return null
}

const set_disconnect_mode = (ctx, r) => {
  ctx.state.clientDisconnectMode = r.u32()
  return null
}

const get_disconnect_mode = (ctx) =>
  ctx.reply(0, (w) => w.u32(ctx.state.clientDisconnectMode ?? 0))
