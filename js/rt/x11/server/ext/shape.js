// SHAPE 1.1 — bounding, clip and input shapes on windows.

import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { SHAPE, SHAPE_EVENT } from 'rt:x11/server/protocol/shape.js'
import { shape_notify_event } from 'rt:x11/server/protocol/events.js'
import { deliver_to_client } from 'rt:x11/server/events.js'
import { mark_damage } from 'rt:x11/server/damage.js'
import { absolute_position } from 'rt:x11/server/windows.js'
import { sync_pointer_focus } from 'rt:x11/server/core/pointer-focus.js'
import { rect, extents, translate } from 'rt:x11/server/regions.js'
import {
  kind_name,
  kind_index,
  stored_shape,
  has_shape,
  effective_shape,
  content_rect,
  combine_shape,
  offset_shape,
  clear_shape,
  mask_rects,
} from 'rt:x11/server/shapes.js'

const ZERO = () => rect(0, 0, 0, 0)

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

const notify_shape = (state, window, name) => {
  const base = state.byName?.get('SHAPE')?.firstEvent
  const selected = window.shapeInput
  if (base === undefined || !(selected instanceof Map)) return null
  const stored = stored_shape(window, name)
  const box = extents(stored ?? []) ?? ZERO()
  for (const client of state.clients ?? []) {
    if (client.closed === true || selected.get(client.id) !== true) continue
    deliver_to_client(client, shape_notify_event(client.sequence & 0xffff, {
      event: base + SHAPE_EVENT.Notify,
      kind: kind_index(name),
      window: window.id,
      x: box.x, y: box.y, width: box.width, height: box.height,
      time: state.time,
      shaped: stored !== null,
    }, client.little))
  }
  return null
}

const damage_ancestors = (state, window) => {
  const origin = absolute_position(state, window)
  const border = window.borderWidth ?? 0
  const screen = rect(origin.x - border, origin.y - border, window.width + border * 2, window.height + border * 2)
  for (let current = window; current !== null && current !== undefined;) {
    const base = absolute_position(state, current)
    mark_damage(state, current.id, screen.x - base.x, screen.y - base.y, screen.width, screen.height)
    if (current.parent === 0) break
    current = state.resources.get(current.parent)
  }
  state.hooks?.drawables?.scene_changed?.(state)
  return null
}

const sync_pointer = (state) => {
  const input = state.hooks?.input ?? {}
  if (typeof input.sync_pointer_focus === 'function') input.sync_pointer_focus(state)
  else sync_pointer_focus(state)
  if (typeof input.sync_pointer_cursor === 'function') input.sync_pointer_cursor(state)
  return null
}

const shape_changed = (state, window, name) => {
  notify_shape(state, window, name)
  damage_ancestors(state, window)
  sync_pointer(state)
  return null
}

export const apply_shape = (state, window, kind, op, incoming) => {
  const name = kind_name(kind)
  const next = combine_shape(window, name, op, incoming)
  shape_changed(state, window, name)
  return next
}

export const clear_window_shape = (state, window, kind) => {
  clear_shape(window, kind)
  shape_changed(state, window, kind_name(kind))
  return null
}


const rectangles = (ctx, r) => {
  const op = r.u8()
  const kind = r.u8()
  r.u8()
  r.u8()
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  const x = r.i16()
  const y = r.i16()
  const rects = read_rects(r)
  if (window === null) return ctx.error(ERROR.Window, windowId)
  apply_shape(ctx.state, window, kind, op, translate(rects, x, y))
  return null
}

const mask = (ctx, r) => {
  const op = r.u8()
  const kind = r.u8()
  r.skip(2)
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  const x = r.i16()
  const y = r.i16()
  const sourceId = r.u32()
  if (window === null) return ctx.error(ERROR.Window, windowId)
  if (sourceId === 0) {
    const name = kind_name(kind)
    if (clear_shape(window, name)) shape_changed(ctx.state, window, name)
    return null
  }
  const source = ctx.res(sourceId, 'pixmap')
  if (source === null) return ctx.error(ERROR.Pixmap, sourceId)
  if (source.depth !== 1) return ctx.error(ERROR.Match, sourceId)
  apply_shape(ctx.state, window, kind, op, mask_rects(source, x, y, content_rect(window)))
  return null
}

const combine = (ctx, r) => {
  const op = r.u8()
  const destination = r.u8()
  const sourceKind = r.u8()
  r.u8()
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  const x = r.i16()
  const y = r.i16()
  const sourceId = r.u32()
  const sourceWindow = sourceId === 0 ? null : ctx.res(sourceId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  if (sourceId !== 0 && sourceWindow === null) return ctx.error(ERROR.Window, sourceId)
  const source = sourceWindow === null
    ? []
    : translate(effective_shape(sourceWindow, kind_name(sourceKind)), x, y)
  apply_shape(ctx.state, window, destination, op, source)
  return null
}

const offset = (ctx, r) => {
  const kind = r.u8()
  r.skip(3)
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  const x = r.i16()
  const y = r.i16()
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const name = kind_name(kind)
  if (offset_shape(window, name, x, y) !== null) shape_changed(ctx.state, window, name)
  return null
}

const query_extents = (ctx, r) => {
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const bounding = extents(effective_shape(window, 'bounding')) ?? ZERO()
  const clip = extents(effective_shape(window, 'clip')) ?? ZERO()
  return ctx.reply(0, (w) => {
    w.u8(has_shape(window, 'bounding') ? 1 : 0).u8(has_shape(window, 'clip') ? 1 : 0).pad(2)
    write_rect(w, bounding)
    write_rect(w, clip)
  })
}

const select_input = (ctx, r) => {
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  const enabled = r.u8() !== 0
  r.skip(3)
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const table = window.shapeInput ?? (window.shapeInput = new Map())
  table.set(ctx.client.id, enabled)
  return null
}

const input_selected = (ctx, r) => {
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const enabled = window.shapeInput?.get(ctx.client.id) ?? false
  return ctx.reply(enabled ? 1 : 0)
}

const get_rectangles = (ctx, r) => {
  const windowId = r.u32()
  const window = ctx.res(windowId, 'window')
  const kind = r.u8()
  r.skip(3)
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const rects = stored_shape(window, kind_name(kind)) ?? effective_shape(window, kind_name(kind))
  return ctx.reply(0, (w) => {
    w.u32(rects.length).pad(20)
    for (const box of rects) write_rect(w, box)
  })
}

