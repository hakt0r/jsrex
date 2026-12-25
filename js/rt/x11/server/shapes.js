// shapes — window SHAPE regions: explicit shapes, effective fallbacks and
// depth-1 bitmap conversion. Shape coordinates are relative to the window's
// content origin; the default bounding shape includes the border, matching
// Xorg's ShapeQueryExtents, while the default clip shape is the content rect.

import { rect, contains, intersect, intersect_rect, subtract, union, translate, invert, valid } from './regions.js'
import { bitmap_of } from './bitmap.js'
import { SHAPE_OP } from './protocol/shape.js'

export const SHAPE_KINDS = Object.freeze(['bounding', 'clip', 'input'])

export const kind_name = (kind) => {
  if (typeof kind === 'string') return SHAPE_KINDS.includes(kind) ? kind : 'bounding'
  return SHAPE_KINDS[kind] ?? 'bounding'
}

export const kind_index = (name) => {
  const index = SHAPE_KINDS.indexOf(name)
  return index < 0 ? 0 : index
}

export const ensure_shapes = (window) =>
  window.shapes ?? (window.shapes = { bounding: null, clip: null, input: null })

export const stored_shape = (window, kind) => {
  const shapes = window?.shapes
  return shapes === null || shapes === undefined ? null : shapes[kind_name(kind)] ?? null
}

export const has_shape = (window, kind) => stored_shape(window, kind) !== null

export const render_shaped = (window) => has_shape(window, 'bounding') || has_shape(window, 'clip')

const border_of = (window) => window.borderWidth ?? 0

export const content_rect = (window) => rect(0, 0, window.width, window.height)

export const outer_rect = (window) => {
  const border = border_of(window)
  return rect(-border, -border, window.width + border * 2, window.height + border * 2)
}

export const default_shape = (window, kind) =>
  kind === 'clip' ? [content_rect(window)] : [outer_rect(window)]

export const effective_shape = (window, kind) => {
  const name = kind_name(kind)
  const stored = stored_shape(window, name)
  if (stored !== null) return stored
  if (name === 'input') return effective_shape(window, 'bounding')
  return default_shape(window, name)
}

export const render_shape = (window) => {
  if (!render_shaped(window)) return null
  const bounds = [outer_rect(window)]
  const bounding = stored_shape(window, 'bounding') ?? bounds
  const clip = stored_shape(window, 'clip') ?? bounds
  return intersect(bounding, clip)
}

export const input_contains = (window, x, y) => contains(effective_shape(window, 'input'), x, y)

export const combined = (op, current, incoming, bounds) => {
  switch (op) {
    case SHAPE_OP.Set: return incoming
    case SHAPE_OP.Union: return union(current, incoming)
    case SHAPE_OP.Intersect: return intersect(current, incoming)
    case SHAPE_OP.Subtract: return subtract(current, incoming)
    case SHAPE_OP.Invert: return invert(incoming, bounds)
    default: return current
  }
}

export const combine_shape = (window, kind, op, incoming) => {
  const name = kind_name(kind)
  const next = combined(op, effective_shape(window, name), incoming, content_rect(window))
  ensure_shapes(window)[name] = next
  return next
}

export const set_shape = (window, kind, rects) => {
  const name = kind_name(kind)
  ensure_shapes(window)[name] = rects
  return rects
}

export const clear_shape = (window, kind) => {
  const name = kind_name(kind)
  if (stored_shape(window, name) === null) return false
  ensure_shapes(window)[name] = null
  return true
}

export const offset_shape = (window, kind, dx, dy) => {
  const name = kind_name(kind)
  const current = stored_shape(window, name)
  if (current === null) return null
  return set_shape(window, name, translate(current, dx, dy))
}

const bits_of = (source) => {
  const shadow = bitmap_of(source)
  if (shadow !== null) return shadow
  if (source?.depth !== 1) return null
  const bits = source.bitmap
  return bits instanceof Uint8Array && bits.length === source.width * source.height ? bits : null
}

const runs_of = (bits, width, height) => {
  const out = []
  let active = new Map()
  for (let y = 0; y < height; y++) {
    const next = new Map()
    let x = 0
    while (x < width) {
      while (x < width && bits[y * width + x] === 0) x += 1
      const start = x
      while (x < width && bits[y * width + x] !== 0) x += 1
      if (x <= start) break
      const key = `${start}:${x - start}`
      const existing = active.get(key)
      if (existing !== undefined) {
        existing.height += 1
        next.set(key, existing)
        continue
      }
      const box = rect(start, y, x - start, 1)
      out.push(box)
      next.set(key, box)
    }
    active = next
  }
  return out
}

export const mask_rects = (source, dx, dy, bounds) => {
  const bits = bits_of(source)
  if (bits === null) return []
  const rects = runs_of(bits, source.width, source.height).map((box) =>
    rect(box.x + dx, box.y + dy, box.width, box.height))
  return rects.map((box) => intersect_rect(box, bounds)).filter((box) => box !== null && valid(box))
}
