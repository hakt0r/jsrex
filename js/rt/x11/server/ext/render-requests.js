import { PICT_OP } from 'rt:x11/server/protocol/render.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { FILTER_NAMES, FILTER_ALIASES, canonical_filter } from './render-filters.js'
import {
  create_picture, free_picture, picture_format, read_picture_values, read_linear_gradient,
  read_radial_gradient, read_conical_gradient, set_clip_mask, set_clip_rectangles,
} from 'rt:x11/server/pictures.js'
import { rect } from 'rt:x11/server/regions.js'
import {
  BAD_DRAWABLE, BAD_PICTURE, blend_of, clip_of, mark, damage_box, drawable_record, mask_layer,
  draw_source, rgba_of, clear, compose_request,
} from './render-paint.js'
import { create_anim_cursor_resource } from '../core/cursor.js'

const BAD_ID_CHOICE = 14
const MATRIX_ELEMENTS = 9
const FIXED_ONE = 65536
const the_error = (error) => error

const render_of = (state) => state.hooks.render

export const create = (ctx, r) => {
  const pid = r.u32()
  const drawable = r.u32()
  const format = r.u32()
  const values = read_picture_values(r, r.u32())
  if (ctx.res(drawable, 'drawable') === null) return ctx.error(BAD_DRAWABLE, drawable)
  if (ctx.state.resources.has(pid)) return ctx.error(BAD_ID_CHOICE, pid)
  create_picture(ctx.state, ctx.client, pid, drawable, format, values)
  return null
}

export const change = (ctx, r) => {
  const id = r.u32()
  const values = read_picture_values(r, r.u32())
  const picture = ctx.res(id, 'picture')
  if (picture === null) return ctx.error(BAD_PICTURE, id)
  set_clip_mask(picture, values)
  picture.values = { ...picture.values, ...values }
  picture.gradientImage = null
  picture.gradientMask = null
  return null
}

export const set_clip = (ctx, r) => {
  const id = r.u32()
  const picture = ctx.res(id, 'picture')
  const xOrigin = r.i16()
  const yOrigin = r.i16()
  const rectangles = []
  while (r.remaining >= 8) rectangles.push(rect(r.i16(), r.i16(), r.u16(), r.u16()))
  if (picture === null) return ctx.error(BAD_PICTURE, id)
  set_clip_rectangles(picture, { xOrigin, yOrigin, rectangles })
  return null
}

export const free = (ctx, r) => {
  const id = r.u32()
  if (ctx.res(id, 'picture') === null) return ctx.error(BAD_PICTURE, id)
  free_picture(ctx.state, id)
  return null
}

export const set_transform = (ctx, r) => {
  const id = r.u32()
  const transform = Array.from({ length: MATRIX_ELEMENTS }, () => r.i32() / FIXED_ONE)
  const picture = ctx.res(id, 'picture')
  if (picture === null) return ctx.error(BAD_PICTURE, id)
  picture.transform = transform
  picture.gradientImage = null
  picture.gradientMask = null
  return null
}

export const composite = (ctx, r) => {
  const op = r.u8()
  r.pad(3)
  const srcId = r.u32()
  const maskId = r.u32()
  const dstId = r.u32()
  const srcX = r.i16()
  const srcY = r.i16()
  const maskX = r.i16()
  const maskY = r.i16()
  const dstX = r.i16()
  const dstY = r.i16()
  const width = r.u16()
  const height = r.u16()
  const request = compose_request(ctx, srcId, maskId, dstId)
  if (request.error !== undefined) return request.error
  const box = rect(dstX, dstY, width, height)
  const clip = clip_of(ctx.state, request.picture, box)
  if (clip === null) return null
  const dest = { target: request.target, box, clip, blend: blend_of(op), picture: request.picture }
  if (blend_of(op) === 'dst') return null
  if (op === PICT_OP.Clear) clear(ctx.state, dest)
  else {
    const mask = request.mask === null ? null : mask_layer(ctx, request.mask)
    const coords = { srcX, srcY, maskX, maskY }
    draw_source(ctx, dest, request.source, mask, coords)
  }
  mark(ctx.state, request.picture.drawable, damage_box(box, clip))
  return null
}

const channel8 = (value) => (value ?? 0) >>> 8

const color_pixel = (color) =>
  ((channel8(color.alpha) << 24) | (channel8(color.red) << 16) | (channel8(color.green) << 8) | channel8(color.blue)) >>> 0

const push_rect_vertices = (vertices, box, shade) => {
  const left = box.x, top = box.y, right = box.x + box.width, bottom = box.y + box.height
  vertices.push(
    { x: left, y: top, ...shade },
    { x: right, y: top, ...shade },
    { x: left, y: bottom, ...shade },
    { x: left, y: bottom, ...shade },
    { x: right, y: top, ...shade },
    { x: right, y: bottom, ...shade },
  )
}

export const fill_rectangles = (ctx, r) => {
  const op = r.u8()
  r.pad(3)
  const dstId = r.u32()
  const color = { red: r.u16(), green: r.u16(), blue: r.u16(), alpha: r.u16() }
  const picture = ctx.res(dstId, 'picture')
  if (picture === null) return ctx.error(BAD_PICTURE, dstId)
  const target = drawable_record(ctx.state, picture)
  if (target === null) return ctx.error(BAD_DRAWABLE, picture.drawable)
  const blend = blend_of(op)
  const clip = clip_of(ctx.state, picture, null)
  const pixel = color_pixel(color)
  const fill = render_of(ctx.state).fill
  const paint_triangles = render_of(ctx.state).triangles
  const renderer = render_of(ctx.state).renderer_of?.(ctx.state)
  const batch = typeof paint_triangles === 'function' && renderer?.software !== true && target.depth !== 1
  const rgba = rgba_of(pixel)
  const shade = target.depth === 32 || rgba.a !== 0 ? rgba : { ...rgba, a: 1 }
  const vertices = []
  while (r.remaining >= 8) {
    const box = rect(r.i16(), r.i16(), r.u16(), r.u16())
    if (clip === null || blend === 'dst') continue
    if (batch) push_rect_vertices(vertices, box, shade)
    else fill(ctx.state, target, box, pixel, blend, clip, { packed: true })
    mark(ctx.state, picture.drawable, damage_box(box, clip))
  }
  if (vertices.length > 0) paint_triangles(ctx.state, target, vertices, blend, clip)
  return null
}

const create_source = (ctx, pid, source) => {
  if (ctx.state.resources.has(pid)) return ctx.error(BAD_ID_CHOICE, pid)
  const picture = create_picture(ctx.state, ctx.client, pid, 0, picture_format(32).id, {})
  if (picture !== null) picture.source = source
  return null
}

export const solid_fill = (ctx, r) => {
  const pid = r.u32()
  const color = { red: r.u16(), green: r.u16(), blue: r.u16(), alpha: r.u16() }
  return create_source(ctx, pid, { type: 'solid', color })
}

const gradient_source = (read) => (ctx, r) => create_source(ctx, r.u32(), read(r))

export const linear_gradient = gradient_source(read_linear_gradient)
export const radial_gradient = gradient_source(read_radial_gradient)
export const conical_gradient = gradient_source(read_conical_gradient)

export const create_cursor = (ctx, r) => {
  const id = r.u32()
  const source = r.u32()
  const x = r.u16()
  const y = r.u16()
  const picture = ctx.res(source, 'picture')
  if (picture === null) return ctx.error(BAD_PICTURE, source)
  if (ctx.state.resources.has(id)) return ctx.error(BAD_ID_CHOICE, id)
  const cursor = { type: 'cursor', kind: 'picture', id, owner: ctx.client.id, source, x, y }
  ctx.state.resources.set(id, cursor)
  const hook = ctx.state.hooks?.cursor?.cursor_from_pixmaps
  if (typeof hook === 'function') {
    Promise.resolve(hook(ctx.state, picture, null, null, null, x, y, cursor)).catch(the_error)
  }
  return null
}

export const create_anim_cursor = (ctx, r) => {
  const id = r.u32()
  const frames = []
  while (r.remaining >= 8) frames.push({ cursor: r.u32(), delay: r.u32() })
  return create_anim_cursor_resource(ctx, id, frames)
}

export const set_picture_filter = (ctx, r) => {
  const id = r.u32()
  const length = r.u16()
  r.pad(2)
  const name = r.string8(length)
  r.align()
  const values = []
  while (r.remaining >= 4) values.push(r.u32())
  const picture = ctx.res(id, 'picture')
  if (picture === null) return ctx.error(BAD_PICTURE, id)
  const filter = canonical_filter(name)
  if (filter === null) return ctx.error(ERROR.Match, 0)
  picture.values.filter = filter
  picture.values.filterValues = values
  picture.gradientImage = null
  picture.gradientMask = null
  return null
}

export const query_filters = (ctx, r) => {
  const drawable = r.u32()
  if (ctx.res(drawable, 'drawable') === null) return ctx.error(BAD_DRAWABLE, drawable)
  return ctx.reply(0, (w) => {
    w.u32(FILTER_NAMES.length).u32(FILTER_NAMES.length).pad(16)
    for (const alias of FILTER_ALIASES) w.u16(alias)
    w.align()
    for (const name of FILTER_NAMES) {
      w.u8(name.length)
      w.string8(name)
    }
  })
}
