// RENDER 0.11 — pictures, compositing, gradients and the PictFormat query.

import { RENDER } from 'rt:x11/server/protocol/render.js'
import { PICT_FORMATS, picture_format, write_pict_format, write_pict_depth } from 'rt:x11/server/pictures.js'
import { trapezoids, polygon, SHAPE_DRAW } from './render-shapes.js'
import {
  create_glyph_set, reference_glyph_set, free_glyph_set, add_glyphs, free_glyphs, composite_glyphs,
} from './render-glyphs.js'
import {
  create, change, set_clip, set_transform, free, composite, fill_rectangles, solid_fill,
  linear_gradient, radial_gradient, conical_gradient, create_cursor, create_anim_cursor,
  set_picture_filter, query_filters,
} from './render-requests.js'
import { GLYPH_DRAW } from './render-paint.js'

const SUB_PIXEL_HORIZONTAL_RGB = 1

export const extension = {
  name: 'RENDER',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case RENDER.QueryVersion: return query_version(ctx, r)
      case RENDER.QueryPictFormats: return query_formats(ctx)
      case RENDER.QueryPictIndexValues: return query_index_values(ctx, r)
      case RENDER.CreatePicture: return create(ctx, r)
      case RENDER.ChangePicture: return change(ctx, r)
      case RENDER.SetPictureClipRectangles: return set_clip(ctx, r)
      case RENDER.FreePicture: return free(ctx, r)
      case RENDER.SetPictureTransform: return set_transform(ctx, r)
      case RENDER.Composite: return composite(ctx, r)
      case RENDER.FillRectangles: return fill_rectangles(ctx, r)
      case RENDER.CreateSolidFill: return solid_fill(ctx, r)
      case RENDER.CreateLinearGradient: return linear_gradient(ctx, r)
      case RENDER.CreateRadialGradient: return radial_gradient(ctx, r)
      case RENDER.CreateConicalGradient: return conical_gradient(ctx, r)
      case RENDER.CreateGlyphSet: return create_glyph_set(ctx, r)
      case RENDER.ReferenceGlyphSet: return reference_glyph_set(ctx, r)
      case RENDER.FreeGlyphSet: return free_glyph_set(ctx, r)
      case RENDER.AddGlyphs: return add_glyphs(ctx, r)
      case RENDER.FreeGlyphs: return free_glyphs(ctx, r)
      case RENDER.CompositeGlyphs8: return composite_glyphs(ctx, r, 1, GLYPH_DRAW)
      case RENDER.CompositeGlyphs16: return composite_glyphs(ctx, r, 2, GLYPH_DRAW)
      case RENDER.CompositeGlyphs32: return composite_glyphs(ctx, r, 4, GLYPH_DRAW)
      case RENDER.CreateCursor: return create_cursor(ctx, r)
      case RENDER.CreateAnimCursor: return create_anim_cursor(ctx, r)
      case RENDER.SetPictureFilter: return set_picture_filter(ctx, r)
      case RENDER.QueryFilters: return query_filters(ctx, r)
      case RENDER.Trapezoids: return trapezoids(ctx, r, SHAPE_DRAW)
      case RENDER.Triangles: return polygon(ctx, r, 'triangles', SHAPE_DRAW)
      case RENDER.TriStrip: return polygon(ctx, r, 'tri_strip', SHAPE_DRAW)
      case RENDER.TriFan: return polygon(ctx, r, 'tri_fan', SHAPE_DRAW)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx, r) => {
  const client_major = r.u32()
  const client_minor = r.u32()
  const [major, minor] = ctx.extension.version
  const version = client_major === major
    ? [major, Math.min(client_minor, minor)]
    : (client_major < major ? [client_major, client_minor] : [major, minor])
  return ctx.reply(0, (w) => { w.u32(version[0]); w.u32(version[1]) })
}

const query_formats = (ctx) => {
  const screen = ctx.state.screen
  const visuals = screen.depths.reduce((sum, depth) => sum + depth.visuals.length, 0)
  return ctx.reply(0, (w) => {
    w.u32(PICT_FORMATS.length).u32(1).u32(screen.depths.length).u32(visuals).u32(1).pad(4)
    for (const format of PICT_FORMATS) write_pict_format(w, format)
    w.u32(screen.depths.length).u32(picture_format(screen.rootDepth).id)
    for (const depth of screen.depths) write_pict_depth(w, depth)
    w.u32(SUB_PIXEL_HORIZONTAL_RGB)
  })
}

const query_index_values = (ctx, r) => {
  r.u32()
  const map = ctx.state.resources.get(ctx.state.screen.defaultColormap)
  const entries = map?.entries ?? new Map()
  return ctx.reply(0, (w) => {
    w.u32(entries.size).pad(20)
    for (const [pixel, color] of entries) w.u32(pixel).u16(color.red).u16(color.green).u16(color.blue).u16(0xffff)
  })
}
