// render-shapes — trapezoids, triangles, tri-strips and tri-fans as vertex lists.

const FIXED_SHIFT = 16
const TRAPEZOID_SIZE = 40

const fixed = (value) => Math.round(value / (1 << FIXED_SHIFT))

const triangle_vertices = (points, api, pixel) => {
  const vertices = []
  for (let index = 0; index + 2 < points.length; index += 3) {
    vertices.push(api.vertex(points[index], pixel), api.vertex(points[index + 1], pixel), api.vertex(points[index + 2], pixel))
  }
  return vertices
}

const strip_vertices = (points, api, pixel) => {
  const vertices = []
  for (let index = 0; index + 2 < points.length; index++) {
    vertices.push(api.vertex(points[index], pixel), api.vertex(points[index + 1], pixel), api.vertex(points[index + 2], pixel))
  }
  return vertices
}

const fan_vertices = (points, api, pixel) => {
  const vertices = []
  for (let index = 1; index + 1 < points.length; index++) {
    vertices.push(api.vertex(points[0], pixel), api.vertex(points[index], pixel), api.vertex(points[index + 1], pixel))
  }
  return vertices
}

const read_points = (r, element) => {
  const points = []
  while (r.remaining >= element) points.push({ x: fixed(r.i32()), y: fixed(r.i32()) })
  return points
}

export const trapezoids = (ctx, r, api) => {
  const op = r.u8()
  r.pad(3)
  const srcId = r.u32()
  const dstId = r.u32()
  r.u32()
  r.i16()
  r.i16()
  const request = api.compose(ctx, srcId, dstId)
  if (request.error !== undefined) return request.error
  const pixel = api.color(ctx, request.source)
  const vertices = []
  while (r.remaining >= TRAPEZOID_SIZE) {
    const top = fixed(r.i32())
    const bottom = fixed(r.i32())
    const leftTop = { x: fixed(r.i32()), y: top }
    r.i32()
    const leftBottom = { x: fixed(r.i32()), y: bottom }
    r.i32()
    const rightTop = { x: fixed(r.i32()), y: top }
    r.i32()
    const rightBottom = { x: fixed(r.i32()), y: bottom }
    r.i32()
    vertices.push(
      api.vertex(leftTop, pixel), api.vertex(rightTop, pixel), api.vertex(rightBottom, pixel),
      api.vertex(leftTop, pixel), api.vertex(rightBottom, pixel), api.vertex(leftBottom, pixel),
    )
  }
  api.draw(ctx, request, vertices, op)
  return null
}

export const polygon = (ctx, r, method, element, api) => {
  const op = r.u8()
  r.pad(3)
  const srcId = r.u32()
  const dstId = r.u32()
  r.u32()
  r.i16()
  r.i16()
  const request = api.compose(ctx, srcId, dstId)
  if (request.error !== undefined) return request.error
  const pixel = api.color(ctx, request.source)
  const points = read_points(r, element === 24 ? 8 : element)
  const vertices = method === 'triangles'
    ? triangle_vertices(points, api, pixel)
    : method === 'tri_strip' ? strip_vertices(points, api, pixel) : fan_vertices(points, api, pixel)
  api.draw(ctx, request, vertices, op)
  return null
}
