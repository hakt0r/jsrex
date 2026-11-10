// core/draw — pixmaps, graphics contexts, area copies and images.

import { CORE, ERROR, EVENT_MASK } from '../protocol/opcodes.js'
import { expose_event, graphics_expose_event, no_expose_event } from '../protocol/events.js'
import { add_resource, client_owns, free_resource } from '../resources.js'
import { mark_damage } from '../damage.js'
import { deliver_masked, deliver_to_client } from '../events.js'
import { is_viewable } from '../windows.js'
import { DEFAULT_GC_VALUES, copy_gc_values, read_gc_values } from './gc.js'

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
const free_pixmap = (ctx) => {
  const id = ctx.req.r.u32()
  const record = ctx.res(id, 'pixmap')
  if (record === null) return ctx.error(ERROR.Pixmap, id)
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
  Object.assign(gc.values, read_gc_values(r, mask))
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
  return null
}
const free_gc = (ctx) => {
  const id = ctx.req.r.u32()
  if (ctx.res(id, 'gc') === null) return ctx.error(ERROR.GContext, id)
  free_resource(ctx.state, id)
  return null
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
  if (window.attributes.backgroundNone !== true) {
    mark_damage(state, id, x, y, width, height)
    render(state).fill(state, window, { x, y, width, height }, window.attributes.backgroundPixel, 'src')
  }
  if (exposures && is_viewable(state, window)) {
    deliver_masked(state, window, EVENT_MASK.Exposure, (client, seq) =>
      expose_event(seq, { window: id, x, y, width, height, count: 0 }, client.little))
  }
  return null
}
const copy_area = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const srcId = r.u32()
  const dstId = r.u32()
  const gcId = r.u32()
  const srcX = r.i16()
  const srcY = r.i16()
  const dstX = r.i16()
  const dstY = r.i16()
  const width = r.u16()
  const height = r.u16()
  const src = ctx.res(srcId, 'drawable')
  if (src === null) return ctx.error(ERROR.Drawable, srcId)
  const dst = ctx.res(dstId, 'drawable')
  if (dst === null) return ctx.error(ERROR.Drawable, dstId)
  const gc = ctx.res(gcId, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, gcId)
  const from = { x: srcX, y: srcY, width, height }
  const to = { x: dstX, y: dstY, width, height }
  mark_damage(state, dstId, dstX, dstY, width, height)
  render(state).copy(state, dst, src, from, to)
  return copy_exposures(ctx, gc, { src, dst, from, to, major: CORE.CopyArea })
}
const copy_plane = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const srcId = r.u32()
  const dstId = r.u32()
  const gcId = r.u32()
  const srcX = r.i16()
  const srcY = r.i16()
  const dstX = r.i16()
  const dstY = r.i16()
  const width = r.u16()
  const height = r.u16()
  const bitPlane = r.u32()
  const src = ctx.res(srcId, 'drawable')
  if (src === null) return ctx.error(ERROR.Drawable, srcId)
  const dst = ctx.res(dstId, 'drawable')
  if (dst === null) return ctx.error(ERROR.Drawable, dstId)
  const gc = ctx.res(gcId, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, gcId)
  const from = { x: srcX, y: srcY, width, height }
  const to = { x: dstX, y: dstY, width, height }
  mark_damage(state, dstId, dstX, dstY, width, height)
  if (bitPlane === 1) {
    render(state).copy(state, dst, src, from, to)
  } else {
    render(state).fill(state, dst, to, gc.values.foreground, 'src')
  }
  return copy_exposures(ctx, gc, { src, dst, from, to, major: CORE.CopyPlane })
}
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
const to_bgra = (data, spec, little, depth) => {
  const { width, height, leftPad } = spec
  const rowBytes = width * 4 + (leftPad >> 3)
  if (data.length < rowBytes * height) return null
  const out = new Uint8Array(width * height * 4)
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const value = view.getUint32(y * rowBytes + (leftPad >> 3) + x * 4, little)
      const dst = (y * width + x) * 4
      out[dst] = value & 0xff
      out[dst + 1] = (value >>> 8) & 0xff
      out[dst + 2] = (value >>> 16) & 0xff
      out[dst + 3] = depth === 32 ? (value >>> 24) & 0xff : 0xff
    }
  }
  return out
}
const put_image = (ctx) => {
  const { state, req } = ctx
  const r = req.r
  const format = req.data
  const drawableId = r.u32()
  const gcId = r.u32()
  const width = r.u16()
  const height = r.u16()
  const dstX = r.i16()
  const dstY = r.i16()
  const leftPad = r.u8()
  r.u8()
  r.pad(2)
  const data = r.rest()
  const drawable = ctx.res(drawableId, 'drawable')
  if (drawable === null) return ctx.error(ERROR.Drawable, drawableId)
  const gc = ctx.res(gcId, 'gc')
  if (gc === null) return ctx.error(ERROR.GContext, gcId)
  mark_damage(state, drawableId, dstX, dstY, width, height)
  if (format !== 2) return null
  const renderer = render(state).renderer_of(state)
  if (renderer === null) return null
  const bytes = to_bgra(data, { width, height, leftPad }, ctx.client.little, drawable.depth)
  if (bytes === null) return null
  const image = drawables(state).drawable_image(state, drawable)
  if (image === null) return null
  drawables(state).mark_painted(drawable)
  renderer.queue({ kind: 'upload', image, x: dstX, y: dstY, width, height, stride: width * 4, bytes })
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
