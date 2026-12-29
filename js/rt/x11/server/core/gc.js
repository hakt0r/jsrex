// core/gc — graphics-context value parsing shared by CreateGC and ChangeGC.

import { GC } from '../protocol/opcodes.js'
import { bitmap_of } from '../bitmap.js'

const byte = (slot) => slot & 0xff
const word = (slot) => slot & 0xffff
const short = (slot) => (slot << 16) >> 16
const flag = (slot) => (slot & 0xff) !== 0

export const GC_FIELDS = [
  { bit: GC.Function, key: 'function', extract: byte },
  { bit: GC.PlaneMask, key: 'planeMask', extract: (v) => v >>> 0 },
  { bit: GC.Foreground, key: 'foreground', extract: (v) => v >>> 0 },
  { bit: GC.Background, key: 'background', extract: (v) => v >>> 0 },
  { bit: GC.LineWidth, key: 'lineWidth', extract: word },
  { bit: GC.LineStyle, key: 'lineStyle', extract: byte },
  { bit: GC.CapStyle, key: 'capStyle', extract: byte },
  { bit: GC.JoinStyle, key: 'joinStyle', extract: byte },
  { bit: GC.FillStyle, key: 'fillStyle', extract: byte },
  { bit: GC.FillRule, key: 'fillRule', extract: byte },
  { bit: GC.Tile, key: 'tile', extract: (v) => v >>> 0 },
  { bit: GC.Stipple, key: 'stipple', extract: (v) => v >>> 0 },
  { bit: GC.TileStippleXOrigin, key: 'tileStippleXOrigin', extract: short },
  { bit: GC.TileStippleYOrigin, key: 'tileStippleYOrigin', extract: short },
  { bit: GC.Font, key: 'font', extract: (v) => v >>> 0 },
  { bit: GC.SubwindowMode, key: 'subwindowMode', extract: byte },
  { bit: GC.GraphicsExposures, key: 'graphicsExposures', extract: flag },
  { bit: GC.ClipXOrigin, key: 'clipXOrigin', extract: short },
  { bit: GC.ClipYOrigin, key: 'clipYOrigin', extract: short },
  { bit: GC.ClipMask, key: 'clipMask', extract: (v) => v >>> 0 },
  { bit: GC.DashOffset, key: 'dashOffset', extract: word },
  { bit: GC.DashList, key: 'dashes', extract: null },
  { bit: GC.ArcMode, key: 'arcMode', extract: byte },
]

export const DEFAULT_GC_VALUES = Object.freeze({
  function: 3,
  planeMask: 0xffffffff,
  foreground: 0,
  background: 1,
  lineWidth: 0,
  lineStyle: 0,
  capStyle: 1,
  joinStyle: 0,
  fillStyle: 0,
  fillRule: 0,
  tile: 0,
  stipple: 0,
  tileStippleXOrigin: 0,
  tileStippleYOrigin: 0,
  font: 0,
  subwindowMode: 0,
  graphicsExposures: true,
  clipXOrigin: 0,
  clipYOrigin: 0,
  clipMask: 0,
  dashOffset: 0,
  dashes: [],
  arcMode: 0,
})

/** Read a GC value list. All standard fields occupy one CARD32 slot. */
export const read_gc_values = (r, mask) => {
  const values = {}
  for (const field of GC_FIELDS) {
    if ((mask & field.bit) === 0) continue
    if (field.extract === null) {
      const count = r.u8()
      values.dashes = Array.from(r.take(count))
      r.align()
      continue
    }
    values[field.key] = field.extract(r.u32())
  }
  return values
}

export const copy_gc_values = (source, mask) => {
  const values = {}
  for (const field of GC_FIELDS) {
    if ((mask & field.bit) !== 0) values[field.key] = source[field.key]
  }
  return values
}

const intersect = (left, right) => {
  const x = Math.max(left.x, right.x)
  const y = Math.max(left.y, right.y)
  const rightEdge = Math.min(left.x + left.width, right.x + right.width)
  const bottom = Math.min(left.y + left.height, right.y + right.height)
  return rightEdge > x && bottom > y ? { x, y, width: rightEdge - x, height: bottom - y } : null
}

const bounds_of = (drawable) => ({ x: 0, y: 0, width: drawable.width, height: drawable.height })

const mask_covered = (bits, width, height, origin, x, y) => {
  const maskX = x - origin.x
  const maskY = y - origin.y
  return maskX >= 0 && maskX < width && maskY >= 0 && maskY < height && bits[maskY * width + maskX] !== 0
}

const mask_row_runs = (bits, width, height, origin, box, y, active, runs) => {
  const next = new Map()
  const end = box.x + box.width
  for (let x = box.x; x < end;) {
    while (x < end && !mask_covered(bits, width, height, origin, x, y)) x += 1
    const start = x
    while (x < end && mask_covered(bits, width, height, origin, x, y)) x += 1
    if (x <= start) break
    const key = `${start}:${x - start}`
    const existing = active.get(key)
    if (existing !== undefined) {
      existing.height += 1
      next.set(key, existing)
      continue
    }
    const run = { x: start, y, width: x - start, height: 1 }
    runs.push(run)
    next.set(key, run)
  }
  return next
}

const mask_rects = (bits, width, height, origin, box) => {
  const runs = []
  let active = new Map()
  for (let y = box.y; y < box.y + box.height; y++) {
    active = mask_row_runs(bits, width, height, origin, box, y, active, runs)
  }
  return runs
}

const mask_clips = (state, values, box) => {
  const id = values.clipMask ?? 0
  if (id === 0) return null
  const mask = state?.resources?.get(id) ?? null
  if (mask?.type !== 'pixmap' || mask.depth !== 1) return null
  const bits = bitmap_of(mask)
  if (bits === null) return null
  const origin = { x: values.clipXOrigin ?? 0, y: values.clipYOrigin ?? 0 }
  return mask_rects(bits, mask.width, mask.height, origin, box)
}

const rectangle_clips = (values, box) => {
  const originX = values.clipXOrigin ?? 0
  const originY = values.clipYOrigin ?? 0
  return values.clipRectangles.map((entry) =>
    intersect(box, { x: entry.x + originX, y: entry.y + originY, width: entry.width, height: entry.height }))
    .filter((entry) => entry !== null)
}

export const gc_is_clipped = (gc) => {
  const values = gc?.values ?? {}
  return values.clipRectangles !== undefined || (values.clipMask ?? 0) !== 0
}

export const gc_clip_regions = (state, gc, drawable, box) => {
  const values = gc?.values ?? {}
  const limited = intersect(box ?? bounds_of(drawable), bounds_of(drawable))
  if (limited === null) return []
  if (values.clipRectangles !== undefined) return rectangle_clips(values, limited)
  const masked = mask_clips(state, values, limited)
  return masked === null ? [limited] : masked
}

export const gc_clip = (state, gc, drawable, box) =>
  gc_is_clipped(gc) ? gc_clip_regions(state, gc, drawable, box) : null

export const clipped_copy = (source, target, srcRect, dstRect) => {
  const width = Math.min(srcRect.width, dstRect.width)
  const height = Math.min(srcRect.height, dstRect.height)
  const dx = dstRect.x - srcRect.x
  const dy = dstRect.y - srcRect.y
  const left = Math.max(srcRect.x, 0, -dx)
  const top = Math.max(srcRect.y, 0, -dy)
  const right = Math.min(srcRect.x + width, source.width, target.width - dx)
  const bottom = Math.min(srcRect.y + height, source.height, target.height - dy)
  if (!(right > left) || !(bottom > top)) return null
  const copied = { width: right - left, height: bottom - top }
  return {
    src: { x: left, y: top, width: copied.width, height: copied.height },
    dst: { x: left + dx, y: top + dy, width: copied.width, height: copied.height },
  }
}
