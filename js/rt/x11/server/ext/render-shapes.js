// render-shapes — trapezoids, triangles, tri-strips and tri-fans as vertex lists.

import { RENDER_ERROR } from 'rt:x11/server/protocol/render.js'
import { PICT_FORMATS } from 'rt:x11/server/pictures.js'
import { renderer_filter } from './render-filters.js'
import {
  blend_of, clip_of, compose_request, damage_box, draw_gradient_texture, draw_solid, mark, packed_color,
  rgba_of, source_layer,
} from './render-paint.js'
import { draw_coverage_image } from './render-image.js'

const FIXED_SHIFT = 16
const FIXED_SCALE = 1 << FIXED_SHIFT
const TRAPEZOID_SIZE = 40

const fixed = (value) => value / FIXED_SCALE
const render_of = (state) => state.hooks.render

const line_x = (line, y) => {
  const dy = line.p2.y - line.p1.y
  if (dy === 0) return line.p1.x
  return line.p1.x + ((y - line.p1.y) * (line.p2.x - line.p1.x)) / dy
}

const bounds_of = (vertices) => {
  if (vertices.length === 0) return null
  let x = vertices[0].x
  let y = vertices[0].y
  let right = x
  let bottom = y
  for (const point of vertices) {
    x = Math.min(x, point.x)
    y = Math.min(y, point.y)
    right = Math.max(right, point.x)
    bottom = Math.max(bottom, point.y)
  }
  return { x, y, width: right - x, height: bottom - y }
}

const edge = (a, b, x, y) => (x - a.x) * (b.y - a.y) - (y - a.y) * (b.x - a.x)

const in_triangle = (a, b, c, x, y) => {
  const area = edge(a, b, c.x, c.y)
  if (area === 0) return false
  const d1 = edge(a, b, x, y)
  const d2 = edge(b, c, x, y)
  const d3 = edge(c, a, x, y)
  return area > 0 ? d1 >= 0 && d2 >= 0 && d3 >= 0 : d1 <= 0 && d2 <= 0 && d3 <= 0
}

const SAMPLES = [[0.25, 0.25], [0.75, 0.25], [0.25, 0.75], [0.75, 0.75]]

const rasterize = (triangles, box) => {
  const bits = new Uint8Array(box.width * box.height)
  for (let index = 0; index + 2 < triangles.length; index += 3) {
    const [a, b, c] = [triangles[index], triangles[index + 1], triangles[index + 2]]
    const left = Math.max(box.x, Math.floor(Math.min(a.x, b.x, c.x)))
    const top = Math.max(box.y, Math.floor(Math.min(a.y, b.y, c.y)))
    const right = Math.min(box.x + box.width, Math.ceil(Math.max(a.x, b.x, c.x)))
    const bottom = Math.min(box.y + box.height, Math.ceil(Math.max(a.y, b.y, c.y)))
    for (let y = top; y < bottom; y++) {
      for (let x = left; x < right; x++) {
        let mask = 0
        for (let sample = 0; sample < SAMPLES.length; sample++) {
          const [dx, dy] = SAMPLES[sample]
          if (in_triangle(a, b, c, x + dx, y + dy)) mask |= 1 << sample
        }
        if (mask === 0) continue
        bits[(y - box.y) * box.width + (x - box.x)] |= mask
      }
    }
  }
  const coverage = new Uint8Array(bits.length)
  for (let index = 0; index < bits.length; index++) {
    let count = 0
    for (let mask = bits[index]; mask !== 0; mask >>= 1) count += mask & 1
    coverage[index] = Math.round((count * 255) / SAMPLES.length)
  }
  return coverage
}

const coverage_mask = (ctx, target, vertices, box) => {
  const renderer = render_of(ctx.state).renderer_of(ctx.state)
  if (renderer === null) return null
  const image = renderer.image(box.width, box.height, 9)
  if (image === null || image === undefined || image instanceof Error) return null
  const bytes = rasterize(vertices, box)
  renderer.queue({
    kind: 'upload', image, x: 0, y: 0, width: box.width, height: box.height, stride: box.width, bytes,
  })
  return image
}

const draw_shape = (ctx, request, vertices, op, shape) => {
  if (blend_of(op) === 'dst') return
  const clip = clip_of(ctx.state, request.picture, null)
  if (clip === null) return
  const bounds = bounds_of(vertices)
  if (bounds === null) return
  const layer = source_layer(ctx, request.source)
  if (layer === null) return
  const blend = blend_of(op)
  const shift = { x: shape.srcX - Math.floor(shape.origin.x), y: shape.srcY - Math.floor(shape.origin.y) }
  const dest = {
    target: request.target, box: bounds, clip, blend, picture: request.picture, filter: renderer_filter(request.source),
  }
  if (layer.type === 'solid' && shape.maskFormat === 0) {
    const pixel = rgba_of(packed_color(layer.color))
    const colored = vertices.map((vertex) => ({ x: vertex.x, y: vertex.y, ...pixel }))
    render_of(ctx.state).triangles(ctx.state, request.target, colored, blend, clip)
  } else {
    draw_masked(ctx, dest, request, layer, vertices, bounds, shift)
  }
  mark(ctx.state, request.picture.drawable, damage_box(bounds, clip))
}

const draw_masked = (ctx, dest, request, layer, vertices, bounds, shift) => {
  const box = { x: Math.floor(bounds.x), y: Math.floor(bounds.y), width: 0, height: 0 }
  const target = request.target
  const right = Math.min(target.width ?? Infinity, Math.ceil(bounds.x + bounds.width))
  const bottom = Math.min(target.height ?? Infinity, Math.ceil(bounds.y + bounds.height))
  box.x = Math.max(0, box.x)
  box.y = Math.max(0, box.y)
  box.width = right - box.x
  box.height = bottom - box.y
  if (!(box.width > 0) || !(box.height > 0)) return
  const image = coverage_mask(ctx, target, vertices, box)
  if (image === null) return
  const coverage = { image, rect: { x: 0, y: 0, width: box.width, height: box.height }, local: true }
  const local = { ...dest, box }
  if (layer.type === 'solid') draw_solid(ctx, local, layer, coverage)
  else if (layer.type === 'gradient') draw_gradient_texture(ctx, local, layer.picture, coverage, shift)
  else {
    const coords = { srcX: box.x + shift.x, srcY: box.y + shift.y }
    draw_coverage_image(ctx, local, request.source, layer, coords, coverage)
  }
  render_of(ctx.state).renderer_of(ctx.state)?.free_image?.(image)
}

const triangle_vertices = (points) => {
  const vertices = []
  for (let index = 0; index + 2 < points.length; index += 3) {
    vertices.push(points[index], points[index + 1], points[index + 2])
  }
  return vertices
}

const strip_vertices = (points) => {
  const vertices = []
  for (let index = 0; index + 2 < points.length; index++) {
    vertices.push(points[index], points[index + 1], points[index + 2])
  }
  return vertices
}

const fan_vertices = (points) => {
  const vertices = []
  for (let index = 1; index + 1 < points.length; index++) {
    vertices.push(points[0], points[index], points[index + 1])
  }
  return vertices
}

const read_points = (r) => {
  const points = []
  while (r.remaining >= 8) points.push({ x: fixed(r.i32()), y: fixed(r.i32()) })
  return points
}

const read_trapezoids = (r) => {
  const vertices = []
  let origin = null
  while (r.remaining >= TRAPEZOID_SIZE) {
    const top = fixed(r.i32())
    const bottom = fixed(r.i32())
    const left = { p1: { x: fixed(r.i32()), y: fixed(r.i32()) }, p2: { x: fixed(r.i32()), y: fixed(r.i32()) } }
    const right = { p1: { x: fixed(r.i32()), y: fixed(r.i32()) }, p2: { x: fixed(r.i32()), y: fixed(r.i32()) } }
    if (origin === null) origin = { ...left.p1 }
    if (!(bottom > top)) continue
    const leftTop = { x: line_x(left, top), y: top }
    const leftBottom = { x: line_x(left, bottom), y: bottom }
    const rightTop = { x: line_x(right, top), y: top }
    const rightBottom = { x: line_x(right, bottom), y: bottom }
    vertices.push(leftTop, rightTop, rightBottom, leftTop, rightBottom, leftBottom)
  }
  return { vertices, origin }
}

export const trapezoids = (ctx, r, api) => {
  const op = r.u8()
  r.pad(3)
  const srcId = r.u32()
  const dstId = r.u32()
  const maskFormat = r.u32()
  const srcX = r.i16()
  const srcY = r.i16()
  const request = api.compose(ctx, srcId, dstId, maskFormat)
  if (request.error !== undefined) return request.error
  const { vertices, origin } = read_trapezoids(r)
  if (origin === null || vertices.length === 0) return null
  api.draw(ctx, request, vertices, op, { srcX, srcY, origin, maskFormat })
  return null
}

export const polygon = (ctx, r, method, api) => {
  const op = r.u8()
  r.pad(3)
  const srcId = r.u32()
  const dstId = r.u32()
  const maskFormat = r.u32()
  const srcX = r.i16()
  const srcY = r.i16()
  const request = api.compose(ctx, srcId, dstId, maskFormat)
  if (request.error !== undefined) return request.error
  const points = read_points(r)
  if (points.length === 0) return null
  const vertices = method === 'triangles'
    ? triangle_vertices(points)
    : method === 'tri_strip' ? strip_vertices(points) : fan_vertices(points)
  if (vertices.length === 0) return null
  api.draw(ctx, request, vertices, op, { srcX, srcY, origin: points[0], maskFormat })
  return null
}

const compose = (ctx, srcId, dstId, maskFormat) => {
  const request = compose_request(ctx, srcId, 0, dstId)
  if (request.error !== undefined) return request
  if (maskFormat !== 0 && !PICT_FORMATS.some((format) => format.id === maskFormat))
    return { error: ctx.error(RENDER_ERROR.BadPictFormat, maskFormat) }
  return { ...request, maskFormat }
}

export const SHAPE_DRAW = { compose, draw: draw_shape }
