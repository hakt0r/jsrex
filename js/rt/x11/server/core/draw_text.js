// core/draw_text — PolyText and ImageText requests against the built-in font.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { mark_damage } from '../damage.js'
import { CHAR_WIDTH, FONT_ASCENT, FONT_DESCENT } from './fonts.js'
import { gc_clip } from './gc.js'

const render = (state) => state.hooks.render

const paint_text8 = (state, drawable, gc, x, y, bytes) =>
  render(state).paint_text8(state, drawable, gc, x, y, bytes)

const FONT_CHANGE = 255
const FILL_SOLID = 0
const FILL_TILED = 1

const resolve = (ctx, drawableId, gcId) => {
  const drawable = ctx.res(drawableId, 'drawable')
  if (drawable === null) return { error: ctx.error(ERROR.Drawable, drawableId) }
  const gc = ctx.res(gcId, 'gc')
  if (gc === null) return { error: ctx.error(ERROR.GContext, gcId) }
  return { drawable, gc }
}

const text_damage = (state, id, x, y, width, height) =>
  mark_damage(state, id, x, y - FONT_ASCENT, width, height)

const background_rect = (gc, x, y, chars) => {
  const style = gc.values.fillStyle
  if (chars <= 0) return null
  if (style !== FILL_SOLID && style !== FILL_TILED) return null
  return { x, y: y - FONT_ASCENT, width: chars * CHAR_WIDTH, height: FONT_ASCENT + FONT_DESCENT }
}

const paint_image_text = (state, drawable, gc, x, y, chars, bytes, paint) => {
  const box = background_rect(gc, x, y, chars)
  if (box !== null) {
    const clip = gc_clip(state, gc, drawable, box)
    if (clip === null || clip.length > 0) {
      render(state).fill(state, drawable, box, gc.values.background ?? 0, 'src', clip)
    }
  }
  paint(state, drawable, gc, x, y - FONT_ASCENT, bytes)
}

const read_poly_items = (r, unit) => {
  const items = []
  let chars = 0
  while (r.remaining >= 2) {
    const length = r.u8()
    if (length === FONT_CHANGE) {
      r.skip(4)
      continue
    }
    const delta = r.i8()
    const bytes = r.take(length * unit)
    items.push({ delta, bytes, chars: length })
    chars += length
  }
  return { items, chars }
}

const draw_items = (state, drawable, gc, x, y, items, paint) => {
  let pen = x
  for (const item of items) {
    pen += item.delta
    if (item.bytes.length > 0) paint(state, drawable, gc, pen, y - FONT_ASCENT, item.bytes)
    pen += item.chars * CHAR_WIDTH
  }
}

const poly_text = (ctx, unit, paint) => {
  const r = ctx.req.r
  const drawableId = r.u32()
  const gcId = r.u32()
  const x = r.i16()
  const y = r.i16()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const { items, chars } = read_poly_items(r, unit)
  text_damage(ctx.state, drawableId, x, y, chars * CHAR_WIDTH, FONT_ASCENT + FONT_DESCENT)
  draw_items(ctx.state, settled.drawable, settled.gc, x, y, items, paint)
  return null
}

const image_text = (ctx, unit, paint) => {
  const r = ctx.req.r
  const length = ctx.req.data
  const drawableId = r.u32()
  const gcId = r.u32()
  const x = r.i16()
  const y = r.i16()
  const bytes = r.take(length * unit)
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  text_damage(ctx.state, drawableId, x, y, length * CHAR_WIDTH, FONT_ASCENT + FONT_DESCENT)
  paint_image_text(ctx.state, settled.drawable, settled.gc, x, y, length, bytes, paint)
  return null
}

const char2b_bytes = (bytes) => {
  const out = new Uint8Array(bytes.length >> 1)
  for (let index = 0; index < out.length; index++) out[index] = bytes[index * 2 + 1]
  return out
}

const paint_text16 = (state, drawable, gc, x, y, bytes) =>
  paint_text8(state, drawable, gc, x, y, char2b_bytes(bytes))

const poly_text8 = (ctx) => poly_text(ctx, 1, paint_text8)
const poly_text16 = (ctx) => poly_text(ctx, 2, paint_text16)
const image_text8 = (ctx) => image_text(ctx, 1, paint_text8)
const image_text16 = (ctx) => image_text(ctx, 2, paint_text16)

export const DRAW_TEXT_HANDLERS = {
  [CORE.PolyText8]: poly_text8,
  [CORE.PolyText16]: poly_text16,
  [CORE.ImageText8]: image_text8,
  [CORE.ImageText16]: image_text16,
}
