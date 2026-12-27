// pictures — RENDER picture records, the PictFormat table and imported pixmaps.

import { CP } from './protocol/render.js'
import { add_resource } from './resources.js'

export const PICT_TYPE = Object.freeze({ Indexed: 0, Direct: 1 })

const direct = (red, green, blue, alpha) => [...red, ...green, ...blue, ...alpha]

export const PICT_FORMATS = Object.freeze([
  Object.freeze({ id: 1, type: PICT_TYPE.Indexed, depth: 1, direct: null }),
  Object.freeze({ id: 2, type: PICT_TYPE.Indexed, depth: 8, direct: null }),
  Object.freeze({ id: 3, type: PICT_TYPE.Direct, depth: 24, direct: direct([16, 0xff], [8, 0xff], [0, 0xff], [0, 0]) }),
  Object.freeze({ id: 4, type: PICT_TYPE.Direct, depth: 32, direct: direct([16, 0xff], [8, 0xff], [0, 0xff], [24, 0xff]) }),
  Object.freeze({ id: 5, type: PICT_TYPE.Direct, depth: 32, direct: direct([0, 0xff], [8, 0xff], [16, 0xff], [24, 0xff]) }),
  Object.freeze({ id: 6, type: PICT_TYPE.Direct, depth: 8, direct: direct([0, 0], [0, 0], [0, 0], [0, 0xff]) }),
  Object.freeze({ id: 7, type: PICT_TYPE.Direct, depth: 1, direct: direct([0, 0], [0, 0], [0, 0], [0, 1]) }),
])

export const format_by_id = (id) => PICT_FORMATS.find((format) => format.id === id) ?? PICT_FORMATS[2]

const DEPTH_FORMAT = Object.freeze({ 1: 7, 8: 6, 24: 3, 32: 4 })
const FIXED = 65536
const RADIANS = Math.PI / 180
const REPEAT_NORMAL = 1
const REPEAT_REFLECT = 3
const CHANNEL = 0xff

export const picture_format = (depth) => format_by_id(DEPTH_FORMAT[depth] ?? 3)

export const direct_for_depth = (depth) => picture_format(depth).direct

export const create_picture = (state, client, pid, drawable, format, values = {}) => {
  const record = {
    type: 'picture', id: pid, drawable, drawableRecord: state.resources.get(drawable) ?? null,
    format, values: { ...values }, source: null, release: null,
  }
  return add_resource(state, client, pid, record) ? record : null
}

const release_drawable = (state, picture) => {
  const record = picture.drawableRecord ?? state.resources.get(picture.drawable)
  if (record === null || record === undefined || record.type !== 'pixmap' || record.freed !== true) return null
  const shared = [...state.resources.values()].some((other) =>
    other.type === 'picture' && other !== picture && other.drawable === record.id)
  if (shared) return null
  state.hooks?.drawables?.drawable_destroy?.(state, record)
  state.resources.delete(record.id)
  return null
}

export const free_picture = (state, id) => {
  const record = state.resources.get(id) ?? null
  const removed = state.resources.delete(id)
  if (removed && record !== null) release_drawable(state, record)
  return removed
}

export const import_pixmap = (state, client, id, spec) => {
  const record = {
    type: 'pixmap',
    id,
    owner: client.id,
    drawable: 0,
    width: spec.width ?? 0,
    height: spec.height ?? 0,
    depth: spec.depth ?? 24,
    bpp: spec.bpp ?? 32,
    stride: spec.stride ?? 0,
    strides: spec.strides ?? [],
    offsets: spec.offsets ?? [],
    modifier: spec.modifier ?? 0n,
    fd: spec.fd ?? -1,
  }
  state.resources.set(id, record)
  return record
}

export const read_point = (r) => ({ x: r.i32(), y: r.i32() })

export const read_stops = (r) => {
  const count = r.u32()
  const positions = Array.from({ length: count }, () => r.i32())
  return positions.map((x) => ({ x, red: r.u16(), green: r.u16(), blue: r.u16(), alpha: r.u16() }))
}

export const read_linear_gradient = (r) => ({ type: 'linear', p1: read_point(r), p2: read_point(r), stops: read_stops(r) })

export const read_radial_gradient = (r) => ({
  type: 'radial',
  inner: read_point(r),
  outer: read_point(r),
  innerRadius: r.i32(),
  outerRadius: r.i32(),
  stops: read_stops(r),
})

export const read_conical_gradient = (r) => ({
  type: 'conical',
  center: read_point(r),
  angle: r.i32(),
  stops: read_stops(r),
})

export const write_pict_format = (w, format) => {
  w.u32(format.id).u8(format.type).u8(format.depth).pad(2)
  for (const value of format.direct ?? [0, 0, 0, 0, 0, 0, 0, 0]) w.u16(value)
  w.u32(0)
}

export const write_pict_depth = (w, depth) => {
  w.u8(depth.depth).pad(1).u16(depth.visuals.length).pad(4)
  for (const visual of depth.visuals) w.u32(visual.id).u32(picture_format(depth.depth).id)
}

const glyph_stride = (width, depth) => ((width * depth + 31) & ~31) >>> 3

const unpack_one_bit = (row, bitmap, offset, width) => {
  for (let x = 0; x < width; x++) {
    bitmap[offset + x] = (row[x >> 3] & (0x80 >> (x & 7))) !== 0 ? 0xff : 0
  }
}

const unpack_four_bits = (row, bitmap, offset, width) => {
  for (let x = 0; x < width; x++) {
    const byte = row[x >> 1]
    bitmap[offset + x] = ((x & 1) === 0 ? byte >>> 4 : byte & 0x0f) * 17
  }
}

// cairo and Xft ask for 32-bit glyphs whenever the display does subpixel text:
// every channel carries its own coverage. The single-channel atlas keeps the
// strongest channel so RGB-only coverage is never dropped when alpha is zero.
const unpack_alpha = (row, bitmap, offset, width) => {
  for (let x = 0; x < width; x++) {
    const at = x * 4
    bitmap[offset + x] = Math.max(row[at], row[at + 1], row[at + 2], row[at + 3])
  }
}

const unpack_row = (row, bitmap, offset, width, depth) => {
  if (depth === 1) return unpack_one_bit(row, bitmap, offset, width)
  if (depth === 4) return unpack_four_bits(row, bitmap, offset, width)
  if (depth === 32) return unpack_alpha(row, bitmap, offset, width)
  bitmap.set(row.subarray(0, width), offset)
}

const read_bitmap = (r, width, height, depth) => {
  const source_stride = glyph_stride(width, depth)
  const stride = (width + 3) & ~3
  const bitmap = new Uint8Array(stride * height)
  for (let y = 0; y < height; y++) unpack_row(r.take(source_stride), bitmap, y * stride, width, depth)
  return { bitmap, stride }
}

export const read_glyphs = (glyphset, r) => {
  const count = r.u32()
  const ids = []
  for (let i = 0; i < count; i++) ids.push(r.u32())
  const infos = []
  for (let i = 0; i < count; i++) {
    infos.push({ width: r.u16(), height: r.u16(), x: r.i16(), y: r.i16(), xOff: r.i16(), yOff: r.i16() })
  }
  const depth = format_by_id(glyphset.format).depth
  for (let i = 0; i < count; i++) {
    const { width, height, x, y, xOff, yOff } = infos[i]
    const decoded = read_bitmap(r, width, height, depth)
    glyphset.glyphs.set(ids[i], { width, height, x, y, xOff, yOff, depth, bitmap: decoded.bitmap, stride: decoded.stride, atlas: null })
  }
  return ids
}

export const drop_glyphs = (glyphset, r) => {
  const count = r.u32()
  const removed = []
  for (let i = 0; i < count; i++) {
    const id = r.u32()
    const glyph = glyphset.glyphs.get(id)
    if (glyph !== undefined) removed.push(glyph)
    glyphset.glyphs.delete(id)
  }
  return removed
}

const mix = (from, to, t) => Math.round(from + (to - from) * t)

const sample_stops = (stops, position) => {
  if (stops.length === 0) return { red: 0, green: 0, blue: 0, alpha: 0 }
  if (position <= stops[0].x) return stops[0]
  for (let index = 1; index < stops.length; index++) {
    const lower = stops[index - 1]
    const upper = stops[index]
    if (position > upper.x) continue
    const t = (position - lower.x) / ((upper.x - lower.x) || 1)
    return {
      red: mix(lower.red, upper.red, t),
      green: mix(lower.green, upper.green, t),
      blue: mix(lower.blue, upper.blue, t),
      alpha: mix(lower.alpha, upper.alpha, t),
    }
  }
  return stops[stops.length - 1]
}

const channel = (value) => Math.max(0, Math.min(CHANNEL, Math.round((value ?? 0xffff) / 0x101)))

const sorted_stops = (stops) => [...(stops ?? [])].sort((left, right) => left.x - right.x)

const wrapped = (t, repeat) => {
  if (repeat === REPEAT_NORMAL) return t - Math.floor(t)
  if (repeat === REPEAT_REFLECT) {
    const period = ((t % 2) + 2) % 2
    return period > 1 ? 2 - period : period
  }
  return Math.max(0, Math.min(1, t))
}

const linear_t = (source, x, y) => {
  const p1 = { x: source.p1.x / FIXED, y: source.p1.y / FIXED }
  const p2 = { x: source.p2.x / FIXED, y: source.p2.y / FIXED }
  const dx = p2.x - p1.x
  const dy = p2.y - p1.y
  const length = dx * dx + dy * dy
  if (length === 0) return 0
  return ((x - p1.x) * dx + (y - p1.y) * dy) / length
}

const radial_t = (source, x, y) => {
  const center = { x: source.outer.x / FIXED, y: source.outer.y / FIXED }
  const inner = source.innerRadius / FIXED
  const outer = source.outerRadius / FIXED
  const distance = Math.hypot(x - center.x, y - center.y)
  if (outer === inner) return distance >= outer ? 1 : 0
  return (distance - inner) / (outer - inner)
}

const conical_t = (source, x, y) => {
  const center = { x: source.center.x / FIXED, y: source.center.y / FIXED }
  const start = (source.angle / FIXED) * RADIANS
  const angle = Math.atan2(y - center.y, x - center.x) - start
  return angle / (Math.PI * 2)
}

export const gradient_sample = (stops, t) => sample_stops(sorted_stops(stops), Math.max(0, Math.min(1, t)) * FIXED)

export const gradient_color = (source, x, y, repeat = 0) => {
  const stops = sorted_stops(source.stops)
  if (stops.length === 0) return { red: 0, green: 0, blue: 0, alpha: 0 }
  const raw = source.type === 'radial' ? radial_t(source, x, y) : source.type === 'conical' ? conical_t(source, x, y) : linear_t(source, x, y)
  return sample_stops(stops, wrapped(raw, repeat) * FIXED)
}

export const gradient_point = (source, repeat = 0) => {
  if (source.type === 'radial') return { x: source.outer.x / FIXED, y: source.outer.y / FIXED, radius: Math.abs(source.outerRadius / FIXED) }
  if (source.type === 'conical') return { x: source.center.x / FIXED, y: source.center.y / FIXED, radius: 1 }
  return { x: source.p1.x / FIXED, y: source.p1.y / FIXED, radius: 1 }
}

const premultiplied = (value, alpha) => Math.round((channel(value) * alpha) / CHANNEL)

export const gradient_bytes = (source, region, width, height, repeat = 0) => {
  const bytes = new Uint8Array(width * height * 4)
  for (let row = 0; row < height; row++) {
    const y = region.y + ((row + 0.5) * region.height) / height
    for (let column = 0; column < width; column++) {
      const x = region.x + ((column + 0.5) * region.width) / width
      const color = gradient_color(source, x, y, repeat)
      const alpha = channel(color.alpha)
      const offset = (row * width + column) * 4
      bytes[offset] = premultiplied(color.blue, alpha)
      bytes[offset + 1] = premultiplied(color.green, alpha)
      bytes[offset + 2] = premultiplied(color.red, alpha)
      bytes[offset + 3] = alpha
    }
  }
  return bytes
}

export const gradient_coverage = (source, region, width, height, repeat = 0) => {
  const bytes = new Uint8Array(width * height)
  for (let row = 0; row < height; row++) {
    const y = region.y + ((row + 0.5) * region.height) / height
    for (let column = 0; column < width; column++) {
      const x = region.x + ((column + 0.5) * region.width) / width
      bytes[row * width + column] = channel(gradient_color(source, x, y, repeat).alpha)
    }
  }
  return bytes
}

export const read_picture_values = (r, mask) => {
  const values = {}
  if (mask & CP.Repeat) values.repeat = r.u32()
  if (mask & CP.AlphaMap) values.alphaMap = r.u32()
  if (mask & CP.AlphaXOrigin) { values.alphaXOrigin = r.i16(); r.pad(2) }
  if (mask & CP.AlphaYOrigin) { values.alphaYOrigin = r.i16(); r.pad(2) }
  if (mask & CP.ClipXOrigin) { values.clipXOrigin = r.i16(); r.pad(2) }
  if (mask & CP.ClipYOrigin) { values.clipYOrigin = r.i16(); r.pad(2) }
  if (mask & CP.ClipMask) values.clipMask = r.u32()
  if (mask & CP.GraphicsExposure) values.graphicsExposure = r.u32()
  if (mask & CP.SubwindowMode) values.subwindowMode = r.u32()
  if (mask & CP.PolyEdge) values.polyEdge = r.u32()
  if (mask & CP.PolyMode) values.polyMode = r.u32()
  if (mask & CP.Dither) values.dither = r.u32()
  if (mask & CP.ComponentAlpha) values.componentAlpha = r.u32()
  return values
}

// The clip-mask and the clip rectangles are one attribute: whichever request
// touched it last wins, and a None clip-mask never clips (RENDER §14).
export const set_clip_mask = (picture, values) => {
  if (!('clipMask' in values)) return
  picture.values.clip = null
}

// The origin is one picture attribute, shared by the region and the mask; a
// later ChangePicture(CPClipXOrigin) moves whichever clip is set at the time.
export const set_clip_rectangles = (picture, clip) => {
  picture.values.clip = { rectangles: clip.rectangles }
  picture.values.clipXOrigin = clip.xOrigin
  picture.values.clipYOrigin = clip.yOrigin
  picture.values.clipMask = 0
}
