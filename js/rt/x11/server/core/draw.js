// core/draw — pixmaps, graphics contexts, area copies and images.

import { CORE, ERROR, EVENT_MASK, GC } from '../protocol/opcodes.js'
import { expose_event, graphics_expose_event, no_expose_event } from '../protocol/events.js'
import { add_resource, client_owns, free_resource } from '../resources.js'
import { mark_damage } from '../damage.js'
import { deliver_masked, deliver_to_client } from '../events.js'
import { is_viewable } from '../windows.js'
import { bitmap_of } from '../bitmap.js'
import {
  DEFAULT_GC_VALUES, clipped_copy, copy_gc_values, gc_clip, gc_clip_regions, read_gc_values,
} from './gc.js'

const drawables = (state) => state.hooks.drawables
const render = (state) => state.hooks.render

const create_pixmap = (ctx) => {
  const { state, client, req } = ctx
  const r = req.r
  const depth = req.data
  const pid = r.u32()
  const drawableId = r.u32()
  const width = r.u16()
  const height = r.u16()
  if (ctx.res(drawableId, 'drawable') === null) return ctx.error(ERROR.Drawable, drawableId)
  if (!client_owns(client, pid) || state.resources.has(pid)) return ctx.error(ERROR.IDChoice, pid)
  if (width === 0 || height === 0) return ctx.error(ERROR.Value, pid)
  add_resource(state, client, pid, { type: 'pixmap', depth, width, height, drawable: true, backend: null })
  return null
}
const held_by_pictures = (state, id) =>
  [...state.resources.values()].some((record) => record.type === 'picture' && record.drawable === id)
const free_pixmap = (ctx) => {
  const id = ctx.req.r.u32()
  const record = ctx.res(id, 'pixmap')
  if (record === null) return ctx.error(ERROR.Pixmap, id)
  if (held_by_pictures(ctx.state, id)) {
    record.freed = true
    return null
  }
  drawables(ctx.state).drawable_destroy(ctx.state, record)
  free_resource(ctx.state, id)
  return null
}
const create_gc = (ctx) => {
  const { state, client } = ctx
  const r = ctx.req.r
  const cid = r.u32()
  const drawableId = r.u32()
  const mask = r.u32()
  const drawable = ctx.res(drawableId, 'drawable')
  if (drawable === null) return ctx.error(ERROR.Drawable, drawableId)
  if (!client_owns(client, cid) || state.resources.has(cid)) return ctx.error(ERROR.IDChoice, cid)
  const values = { ...DEFAULT_GC_VALUES, ...read_gc_values(r, mask) }
  add_resource(state, client, cid, { type: 'gc', depth: drawable.depth, values })
  return null
}
const change_gc = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const mask = r.u32()
  const gc = ctx.res(id, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, id)
  const values = read_gc_values(r, mask)
  if ((mask & GC.ClipMask) !== 0) gc.values.clipRectangles = undefined
  Object.assign(gc.values, values)
  return null
}
const copy_gc = (ctx) => {
  const r = ctx.req.r
  const srcId = r.u32()
  const dstId = r.u32()
  const mask = r.u32()
  const src = ctx.res(srcId, 'gc')
  if (src === null) return ctx.error(ERROR.GContext, srcId)
  const dst = ctx.res(dstId, 'gc')
  if (dst === null) return ctx.error(ERROR.GContext, dstId)
  Object.assign(dst.values, copy_gc_values(src.values, mask))
  if ((mask & GC.ClipMask) !== 0) dst.values.clipRectangles = src.values.clipRectangles
  return null
}
const set_dashes = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const dashOffset = r.u16()
  const count = r.u16()
  const gc = ctx.res(id, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, id)
  gc.values.dashOffset = dashOffset
  gc.values.dashes = Array.from(r.take(count))
  r.align()
  return null
}
const set_clip_rectangles = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const clipXOrigin = r.i16()
  const clipYOrigin = r.i16()
  const gc = ctx.res(id, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, id)
  const rectangles = []
  while (r.remaining >= 8) {
    rectangles.push({ x: r.i16(), y: r.i16(), width: r.u16(), height: r.u16() })
  }
  gc.values.clipXOrigin = clipXOrigin
  gc.values.clipYOrigin = clipYOrigin
  gc.values.clipRectangles = rectangles
  gc.values.clipMask = 0
  return null
}
const free_gc = (ctx) => {
  const id = ctx.req.r.u32()
  if (ctx.res(id, 'gc') === null) return ctx.error(ERROR.GContext, id)
  free_resource(ctx.state, id)
  return null
}
const intersect_box = (left, right) => {
  const x = Math.max(left.x, right.x), y = Math.max(left.y, right.y)
  const rightEdge = Math.min(left.x + left.width, right.x + right.width)
  const bottom = Math.min(left.y + left.height, right.y + right.height)
  return rightEdge > x && bottom > y ? { x, y, width: rightEdge - x, height: bottom - y } : null
}
const background_tiles = (state, window, box) => {
  const pixmap = state.resources.get(window.attributes.backgroundPixmap)
  if (pixmap?.type !== 'pixmap' || !(pixmap.width > 0) || !(pixmap.height > 0)) return false
  const image = drawables(state).drawable_image(state, pixmap)
  const paint = render(state).image
  if (image === null || image === undefined || typeof paint !== 'function') return false
  const left = Math.floor(box.x / pixmap.width) * pixmap.width
  const top = Math.floor(box.y / pixmap.height) * pixmap.height
  const columns = Math.ceil((box.x + box.width - left) / pixmap.width)
  const rows = Math.ceil((box.y + box.height - top) / pixmap.height)
  if (columns * rows > 1024) {
    paint(state, window, image, { x: 0, y: 0, width: pixmap.width, height: pixmap.height }, box, 'src')
    return true
  }
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      const origin = { x: left + column * pixmap.width, y: top + row * pixmap.height }
      const tile = intersect_box(box, { ...origin, width: pixmap.width, height: pixmap.height })
      if (tile === null) continue
      paint(state, window, image, { x: tile.x - origin.x, y: tile.y - origin.y, width: tile.width, height: tile.height }, tile, 'src')
    }
  }
  return true
}
const clear_area = (ctx) => {
  const { state, req } = ctx
  const r = req.r
  const id = r.u32()
  const x = r.i16()
  const y = r.i16()
  let width = r.u16()
  let height = r.u16()
  const exposures = req.data !== 0
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  if (width === 0) width = window.width - x
  if (height === 0) height = window.height - y
  // A window with a background of None is left untouched (protocol §9); an
  // RGBA popup draws every pixel through the compositor, and filling it here
  // would erase the frame it just presented.
  const area = intersect_box({ x, y, width, height }, { x: 0, y: 0, width: window.width, height: window.height })
  if (area !== null && window.attributes.backgroundNone !== true) {
    mark_damage(state, id, area.x, area.y, area.width, area.height)
    if (!background_tiles(state, window, area)) {
      render(state).fill(state, window, area, window.attributes.backgroundPixel, 'src')
    }
  }
  if (exposures && is_viewable(state, window)) {
    deliver_masked(state, window, EVENT_MASK.Exposure, (client, seq) =>
      expose_event(seq, { window: id, x, y, width, height, count: 0 }, client.little))
  }
  return null
}
const valid_plane = (src, bitPlane) => {
  if (bitPlane === 0 || (bitPlane & (bitPlane - 1)) !== 0) return false
  if (src.depth === 1) return bitPlane === 1
  return src.depth >= 32 || bitPlane < (1 << src.depth)
}
const plane_set = (src, image, bitPlane, x, y) => {
  if (src.depth === 1) {
    const bits = bitmap_of(src)
    return bits === null ? null : bits[y * src.width + x] !== 0
  }
  if (!(image?.pixels instanceof Uint8Array)) return null
  const at = (y * image.width + x) * 4
  const value = (image.pixels[at] | (image.pixels[at + 1] << 8) | (image.pixels[at + 2] << 16) | (image.pixels[at + 3] << 24)) >>> 0
  return (value & bitPlane) !== 0
}
const plane_runs = (ctx, src, dst, gc, valid, bitPlane, clips) => {
  const image = drawables(ctx.state).drawable_image(ctx.state, src)
  const fill = render(ctx.state).fill
  const left = valid.src.x, right = valid.src.x + valid.src.width
  const top = valid.src.y, bottom = valid.src.y + valid.src.height
  for (let y = top; y < bottom; y++) {
    for (let x = left; x < right;) {
      while (x < right && plane_set(src, image, bitPlane, x, y) !== true) x += 1
      const start = x
      while (x < right && plane_set(src, image, bitPlane, x, y) === true) x += 1
      if (x <= start) break
      const run = { x: start - valid.src.x + valid.dst.x, y: y - valid.src.y + valid.dst.y, width: x - start, height: 1 }
      for (const clip of clips) {
        const piece = intersect_box(run, clip)
        if (piece !== null) fill(ctx.state, dst, piece, gc.values.foreground ?? 0, 'src', piece)
      }
    }
  }
}
const copy_plane_draw = (ctx, src, dst, gc, from, to, bitPlane) => {
  const valid = clipped_copy(src, dst, from, to)
  if (valid === null) return null
  const clips = gc_clip(ctx.state, gc, dst, valid.dst)
  if (clips !== null && clips.length === 0) return null
  const areas = clips ?? [valid.dst]
  render(ctx.state).fill(ctx.state, dst, valid.dst, gc.values.background ?? 0, 'src', areas)
  plane_runs(ctx, src, dst, gc, valid, bitPlane, areas)
  return null
}
const copy_drawable = (ctx, with_plane) => {
  const { state } = ctx
  const r = ctx.req.r
  const srcId = r.u32(), dstId = r.u32(), gcId = r.u32()
  const srcX = r.i16(), srcY = r.i16(), dstX = r.i16(), dstY = r.i16()
  const width = r.u16(), height = r.u16()
  const bitPlane = with_plane ? r.u32() : 1
  const src = ctx.res(srcId, 'drawable')
  if (src === null) return ctx.error(ERROR.Drawable, srcId)
  const dst = ctx.res(dstId, 'drawable')
  if (dst === null) return ctx.error(ERROR.Drawable, dstId)
  const gc = ctx.res(gcId, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, gcId)
  if (with_plane && !valid_plane(src, bitPlane)) return ctx.error(ERROR.Value, bitPlane)
  const from = { x: srcX, y: srcY, width, height }
  const to = { x: dstX, y: dstY, width, height }
  mark_damage(state, dstId, dstX, dstY, width, height)
  if (with_plane) copy_plane_draw(ctx, src, dst, gc, from, to, bitPlane)
  else render(state).copy(state, dst, src, from, to, gc)
  const major = with_plane ? CORE.CopyPlane : CORE.CopyArea
  return copy_exposures(ctx, gc, { src, dst, from, to, major })
}
const copy_area = (ctx) => copy_drawable(ctx, false)
const copy_plane = (ctx) => copy_drawable(ctx, true)
const clamp_axis = (start, length, limit) => {
  const low = Math.max(0, start)
  const high = Math.min(limit, start + length)
  return high > low ? { low, high } : null
}
const outside_bands = (source, box) => {
  const across = clamp_axis(box.x, box.width, source.width)
  const down = clamp_axis(box.y, box.height, source.height)
  if (across === null || down === null) return [box]
  const bands = []
  const bottom = box.y + box.height
  const right = box.x + box.width
  if (down.low > box.y) bands.push({ x: box.x, y: box.y, width: box.width, height: down.low - box.y })
  if (down.high < bottom) bands.push({ x: box.x, y: down.high, width: box.width, height: bottom - down.high })
  if (across.low > box.x) bands.push({ x: box.x, y: down.low, width: across.low - box.x, height: down.high - down.low })
  if (across.high < right) bands.push({ x: across.high, y: down.low, width: right - across.high, height: down.high - down.low })
  return bands
}
const shifted = (band, from, to) => ({
  x: band.x - from.x + to.x,
  y: band.y - from.y + to.y,
  width: band.width,
  height: band.height,
})
const clipped = (box, drawable) => {
  const across = clamp_axis(box.x, box.width, drawable.width)
  const down = clamp_axis(box.y, box.height, drawable.height)
  if (across === null || down === null) return null
  return { x: across.low, y: down.low, width: across.high - across.low, height: down.high - down.low }
}
const no_expose = (ctx, dst, major) =>
  deliver_to_client(ctx.client,
    no_expose_event(ctx.client.sequence & 0xffff, { drawable: dst.id, minor: 0, major }, ctx.client.little))
const graphics_expose = (ctx, dst, box, count, major) =>
  deliver_to_client(ctx.client, graphics_expose_event(ctx.client.sequence & 0xffff, {
    drawable: dst.id, x: box.x, y: box.y, width: box.width, height: box.height, minor: 0, count, major,
  }, ctx.client.little))

// A copy with graphics-exposures on leaves the requester waiting for the area
// the source could not cover: xterm's CopyWait blocks on exactly these events,
// so a missing NoExpose wedges the terminal on its first scroll.
const copy_exposures = (ctx, gc, { src, dst, from, to, major }) => {
  if (gc.values.graphicsExposures !== true || from.width === 0 || from.height === 0) return null
  const exposed = outside_bands(src, from)
    .map((band) => clipped(shifted(band, from, to), dst))
    .filter((box) => box !== null)
  if (exposed.length === 0) return no_expose(ctx, dst, major)
  exposed.forEach((box, index) => graphics_expose(ctx, dst, box, exposed.length - index - 1, major))
  return null
}
const to_bgra = (data, spec, little, depth, crop = null) => {
  const { width, height, leftPad } = spec
  const rowBytes = width * 4 + (leftPad >> 3)
  if (data.length < rowBytes * height) return null
  const originX = crop?.x ?? 0, originY = crop?.y ?? 0
  const cropWidth = crop?.width ?? width, cropHeight = crop?.height ?? height
  const out = new Uint8Array(cropWidth * cropHeight * 4)
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength)
  for (let y = 0; y < cropHeight; y++) {
    for (let x = 0; x < cropWidth; x++) {
      const value = view.getUint32((originY + y) * rowBytes + (leftPad >> 3) + (originX + x) * 4, little)
      const dst = (y * cropWidth + x) * 4
      out[dst] = value & 0xff
      out[dst + 1] = (value >>> 8) & 0xff
      out[dst + 2] = (value >>> 16) & 0xff
      out[dst + 3] = depth === 32 ? (value >>> 24) & 0xff : 0xff
    }
  }
  return out
}
const bit_at = (data, rowBytes, row, bit) =>
  (data[row * rowBytes + (bit >> 3)] & (1 << (bit & 7))) !== 0
const each_bit = (data, layout, box, origin, visit) => {
  for (let row = 0; row < box.height; row++) {
    for (let column = 0; column < box.width; column++) {
      const bit = bit_at(data, layout.rowBytes, origin.y + row, layout.bitOffset + origin.x + column)
      visit(row, column, bit)
    }
  }
}
const bits_for_box = (data, layout, box, origin) => {
  const out = new Uint8Array(box.width * box.height * 4)
  each_bit(data, layout, box, origin, (row, column, bit) => {
    if (bit) out.fill(0xff, (row * box.width + column) * 4, (row * box.width + column + 1) * 4)
  })
  return out
}
const shade_bitmap = (drawable, data, layout, box, origin) => {
  const bits = bitmap_of(drawable)
  if (bits === null) return
  each_bit(data, layout, box, origin, (row, column, bit) => {
    bits[(box.y + row) * drawable.width + box.x + column] = bit ? 1 : 0
  })
}
const pixel_bytes = (pixel, depth) => {
  const value = (pixel ?? 0) >>> 0
  return [value & 0xff, (value >>> 8) & 0xff, (value >>> 16) & 0xff, depth === 32 ? (value >>> 24) & 0xff : 0xff]
}
const expanded_bits = (data, layout, box, origin, fg, bg) => {
  const out = new Uint8Array(box.width * box.height * 4)
  each_bit(data, layout, box, origin, (row, column, bit) => {
    out.set(bit ? fg : bg, (row * box.width + column) * 4)
  })
  return out
}
const upload_box = (renderer, image, box, bytes) =>
  renderer.queue({ kind: 'upload', image, x: box.x, y: box.y, width: box.width, height: box.height, stride: box.width * 4, bytes })
const put_image = (ctx) => {
  const { state, req } = ctx
  const r = req.r
  const format = req.data
  const drawableId = r.u32(), gcId = r.u32()
  const width = r.u16(), height = r.u16()
  const dstX = r.i16(), dstY = r.i16()
  const leftPad = r.u8(), depth = r.u8()
  r.pad(2)
  const data = r.rest()
  const drawable = ctx.res(drawableId, 'drawable')
  if (drawable === null) return ctx.error(ERROR.Drawable, drawableId)
  const gc = ctx.res(gcId, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, gcId)
  if (format === 1) {
    if (!(drawable.depth === 1 && depth === 1)) return ctx.error(ERROR.Match, 0)
  } else if (format === 0) {
    if (depth !== 1) return ctx.error(ERROR.Match, 0)
  } else if (format === 2) {
    if (depth !== 0 && depth !== drawable.depth) return ctx.error(ERROR.Match, 0)
  } else return ctx.error(ERROR.Value, format)
  if (!(width > 0) || !(height > 0)) return null
  const box = { x: dstX, y: dstY, width, height }
  const clips = gc_clip_regions(state, gc, drawable, box)
  if (clips.length === 0) return null
  const bitmapTarget = drawable.depth === 1
  const layout = bitmapTarget
    ? format === 2 ? { rowBytes: Math.ceil(width / 32) * 4, bitOffset: 0 } : { rowBytes: Math.ceil((width + leftPad) / 32) * 4, bitOffset: leftPad }
    : { rowBytes: Math.ceil((width + leftPad) / 32) * 4, bitOffset: leftPad }
  if (bitmapTarget) for (const clip of clips) shade_bitmap(drawable, data, layout, clip, { x: clip.x - dstX, y: clip.y - dstY })
  const renderer = render(state).renderer_of(state)
  if (renderer === null) return null
  const image = drawables(state).drawable_image(state, drawable)
  if (image === null) return null
  mark_damage(state, drawableId, dstX, dstY, width, height)
  drawables(state).mark_painted(drawable)
  const fg = pixel_bytes(gc.values.foreground, drawable.depth)
  const bg = pixel_bytes(gc.values.background, drawable.depth)
  for (const clip of clips) {
    const origin = { x: clip.x - dstX, y: clip.y - dstY }
    if (bitmapTarget) upload_box(renderer, image, clip, bits_for_box(data, layout, clip, origin))
    else if (format === 0) upload_box(renderer, image, clip, expanded_bits(data, layout, clip, origin, fg, bg))
    else {
      const bytes = to_bgra(data, { width, height, leftPad }, ctx.client.little, drawable.depth, {
        x: origin.x, y: origin.y, width: clip.width, height: clip.height,
      })
      if (bytes !== null) upload_box(renderer, image, clip, bytes)
    }
  }
  return null
}
const get_image = (ctx) => {
  const { state, req } = ctx
  const r = req.r
  const format = req.data
  const drawableId = r.u32()
  const x = r.i16()
  const y = r.i16()
  const width = r.u16()
  const height = r.u16()
  const planeMask = r.u32()
  const drawable = ctx.res(drawableId, 'drawable')
  if (drawable === null) return ctx.error(ERROR.Drawable, drawableId)
  const depth = format === 1 ? 1 : drawable.depth
  if (render(state).renderer_of(state) !== null) {
    return render(state).queue_readback(state, { client: ctx.client, seq: req.seq, drawable, format, x, y, width, height, depth, planeMask })
  }
  const line = Math.ceil((width * depth) / 32) * 4
  return ctx.reply(depth, (w) => {
    w.u32(drawable.visual ?? 0).pad(20).bytes(new Uint8Array(line * height))
  })
}
export const DRAW_HANDLERS = {
  [CORE.CreatePixmap]: create_pixmap,
  [CORE.FreePixmap]: free_pixmap,
  [CORE.CreateGC]: create_gc,
  [CORE.ChangeGC]: change_gc,
  [CORE.CopyGC]: copy_gc,
  [CORE.SetDashes]: set_dashes,
  [CORE.SetClipRectangles]: set_clip_rectangles,
  [CORE.FreeGC]: free_gc,
  [CORE.ClearArea]: clear_area,
  [CORE.CopyArea]: copy_area,
  [CORE.CopyPlane]: copy_plane,
  [CORE.PutImage]: put_image,
  [CORE.GetImage]: get_image,
}
