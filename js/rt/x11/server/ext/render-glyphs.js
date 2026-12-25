// render-glyphs — glyph sets, AddGlyphs and the CompositeGlyphs text stream.

import { RENDER_ERROR } from 'rt:x11/server/protocol/render.js'
import { PICT_FORMATS, read_glyphs, drop_glyphs } from 'rt:x11/server/pictures.js'

const BAD_ID_CHOICE = 14
const BAD_GLYPH_SET = RENDER_ERROR.BadGlyphSet
const GLYPH_SET_SWITCH = 0xff

const NO_GLYPHS = Object.freeze({
  upload_glyph: () => null,
  glyph_rect: () => null,
  release_glyph: () => null,
})

const glyph_hooks = (state) => state.hooks.ext?.glyphs ?? NO_GLYPHS

const union = (box, next) => {
  if (box === null) return { ...next }
  const right = Math.max(box.x + box.width, next.x + next.width)
  const bottom = Math.max(box.y + box.height, next.y + next.height)
  box.x = Math.min(box.x, next.x)
  box.y = Math.min(box.y, next.y)
  box.width = right - box.x
  box.height = bottom - box.y
  return box
}

const glyph_id = (r, size) => (size === 1 ? r.u8() : size === 2 ? r.u16() : r.u32())

export const create_glyph_set = (ctx, r) => {
  const id = r.u32()
  const format = r.u32()
  if (ctx.state.resources.has(id)) return ctx.error(BAD_ID_CHOICE, id)
  ctx.state.resources.set(id, { type: 'glyphset', id, owner: ctx.client.id, format, glyphs: new Map() })
  return null
}

export const reference_glyph_set = (ctx, r) => {
  const id = r.u32()
  const existing = r.u32()
  const target = ctx.res(existing, 'glyphset')
  if (target === null) return ctx.error(BAD_GLYPH_SET, existing)
  if (ctx.state.resources.has(id)) return ctx.error(BAD_ID_CHOICE, id)
  ctx.state.resources.set(id, { ...target, id, owner: ctx.client.id, glyphs: target.glyphs })
  return null
}

const shared_by_other = (state, glyphset) =>
  [...state.resources.values()].some((other) => other !== glyphset && other.type === 'glyphset' && other.glyphs === glyphset.glyphs)

export const free_glyph_set = (ctx, r) => {
  const id = r.u32()
  const glyphset = ctx.res(id, 'glyphset')
  if (glyphset === null) return ctx.error(BAD_GLYPH_SET, id)
  if (!shared_by_other(ctx.state, glyphset)) {
    const release = glyph_hooks(ctx.state).release_glyph
    for (const glyph of glyphset.glyphs.values()) release(ctx.state, glyph)
  }
  ctx.state.resources.delete(id)
  return null
}

export const add_glyphs = (ctx, r) => {
  const id = r.u32()
  const glyphset = ctx.res(id, 'glyphset')
  if (glyphset === null) return ctx.error(BAD_GLYPH_SET, id)
  const ids = read_glyphs(glyphset, r)
  const upload = glyph_hooks(ctx.state).upload_glyph
  for (const gid of ids) upload(ctx.state, glyphset, gid, glyphset.glyphs.get(gid))
  return null
}

export const free_glyphs = (ctx, r) => {
  const id = r.u32()
  const glyphset = ctx.res(id, 'glyphset')
  if (glyphset === null) return ctx.error(BAD_GLYPH_SET, id)
  const release = glyph_hooks(ctx.state).release_glyph
  for (const glyph of drop_glyphs(glyphset, r)) release(ctx.state, glyph)
  return null
}

export const composite_glyphs = (ctx, r, size, draw) => {
  const op = r.u8()
  r.pad(3)
  const src = r.u32()
  const dst = r.u32()
  const maskFormat = r.u32()
  const glyphsetId = r.u32()
  r.i16()
  r.i16()
  let penX = 0
  let penY = 0
  let glyphset = ctx.res(glyphsetId, 'glyphset')
  if (glyphset === null) return ctx.error(BAD_GLYPH_SET, glyphsetId)
  if (maskFormat !== 0 && !PICT_FORMATS.some((format) => format.id === maskFormat))
    return ctx.error(RENDER_ERROR.BadPictFormat, maskFormat)
  const source = draw.source(ctx, src)
  const destination = draw.destination(ctx, dst)
  if (source === null) return ctx.error(RENDER_ERROR.BadPicture, src)
  if (destination === null) return ctx.error(RENDER_ERROR.BadPicture, dst)
  const destinationPicture = ctx.res(dst, 'picture')
  if (destinationPicture === null) return ctx.error(RENDER_ERROR.BadPicture, dst)
  let box = null
  const items = maskFormat === 0 ? null : []
  const hooks = glyph_hooks(ctx.state)
  while (r.remaining >= 8) {
    const length = r.u8()
    r.skip(3)
    const dx = r.i16()
    const dy = r.i16()
    if (length === GLYPH_SET_SWITCH) {
      const nextId = r.u32()
      const next = ctx.res(nextId, 'glyphset')
      if (next === null) return ctx.error(BAD_GLYPH_SET, nextId)
      glyphset = next
      continue
    }
    penX += dx
    penY += dy
    const count = length
    const ids = []
    for (let index = 0; index < count; index++) ids.push(glyph_id(r, size))
    const padding = (4 - ((count * size) & 3)) & 3
    if (padding > 0) r.skip(padding)
    for (const id of ids) {
      const glyph = glyphset.glyphs.get(id)
      if (glyph === undefined) continue
      const atlas = hooks.glyph_rect(glyphset, id) ?? hooks.upload_glyph(ctx.state, glyphset, id, glyph)
      const boxed = { x: penX - glyph.x, y: penY - glyph.y, width: glyph.width, height: glyph.height }
      if (atlas !== null && glyph.width > 0 && glyph.height > 0) {
        if (items === null) draw.glyph(ctx, destinationPicture, source, { ...atlas }, boxed, op)
        else items.push({ atlas: { ...atlas }, box: boxed })
        box = union(box, boxed)
      }
      penX += glyph.xOff
      penY += glyph.yOff
    }
  }
  if (box !== null) {
    if (items === null) draw.mark(ctx, destinationPicture, box)
    else {
      draw.glyphs(ctx, destinationPicture, source, items, op)
      draw.mark(ctx, destinationPicture, box)
    }
  }
  return null
}
