import { REPEAT } from 'rt:x11/server/protocol/render.js'
import { gradient_bytes, gradient_point, gradient_sample } from 'rt:x11/server/pictures.js'

const FIXED = 65536
const TEXTURE_SIZE = 128
const BAND_LIMIT = 64

const render_of = (state) => state.hooks.render

export const gradient_repeat = (picture) => picture?.values?.repeat ?? REPEAT.None

export const gradient_texture = (ctx, picture, box) => {
  const renderer = render_of(ctx.state).renderer_of(ctx.state)
  const source = picture.source
  if (renderer === null || source === null || source === undefined) return null
  const point = gradient_point(source)
  let radius = Math.max(point.radius ?? 1, 0.5)
  for (const corner of [
    { x: box.x, y: box.y },
    { x: box.x + box.width, y: box.y },
    { x: box.x, y: box.y + box.height },
    { x: box.x + box.width, y: box.y + box.height },
  ]) {
    radius = Math.max(radius, Math.hypot(corner.x - point.x, corner.y - point.y))
  }
  const cached = picture.gradientImage
  const reusable = cached !== undefined && cached !== null && cached.renderer === renderer &&
    cached.type === source.type && cached.radius >= radius
  if (reusable) return cached
  const region = { x: point.x - radius, y: point.y - radius, width: radius * 2, height: radius * 2 }
  const image = renderer.image(TEXTURE_SIZE, TEXTURE_SIZE)
  if (image === null || image === undefined || image instanceof Error) return null
  const bytes = gradient_bytes(source, region, TEXTURE_SIZE, TEXTURE_SIZE, gradient_repeat(picture))
  renderer.queue({
    kind: 'upload', image, x: 0, y: 0, width: TEXTURE_SIZE, height: TEXTURE_SIZE, stride: TEXTURE_SIZE * 4, bytes,
  })
  picture.gradientImage = { renderer, type: source.type, radius, image, point }
  return picture.gradientImage
}

export const draw_linear_bands = (ctx, dest, picture, alphaScale) => {
  const source = picture.source
  const stops = source.stops ?? []
  if (stops.length === 0) return true
  const value = linear_function(source)
  const box = dest.box
  const corners = [
    { x: box.x, y: box.y },
    { x: box.x + box.width, y: box.y },
    { x: box.x + box.width, y: box.y + box.height },
    { x: box.x, y: box.y + box.height },
  ]
  const values = corners.map((corner) => value(corner.x, corner.y))
  const minT = Math.min(...values)
  const maxT = Math.max(...values)
  const repeat = gradient_repeat(picture)
  const breaks = breakpoints(source, minT, maxT, repeat)
  if (breaks.length > BAND_LIMIT + 1) return false
  const paint_triangles = render_of(ctx.state).triangles
  for (let index = 0; index + 1 < breaks.length; index++) {
    const lower = breaks[index]
    const upper = breaks[index + 1]
    if (!(upper > lower)) continue
    let band = clip_polygon(corners, (point) => value(point.x, point.y) - lower)
    band = clip_polygon(band, (point) => upper - value(point.x, point.y))
    if (band.length < 3) continue
    const map = band_mapper(repeat, (lower + upper) / 2)
    const shade = (point) => {
      const mapped = Math.max(0, Math.min(1, map(value(point.x, point.y))))
      const color = gradient_sample(stops, mapped)
      return alphaScale === 1 ? color : { ...color, alpha: Math.round(color.alpha * alphaScale) }
    }
    const vertices = []
    for (let corner = 1; corner + 1 < band.length; corner++) {
      vertices.push(
        gradient_vertex(band[0], shade(band[0])),
        gradient_vertex(band[corner], shade(band[corner])),
        gradient_vertex(band[corner + 1], shade(band[corner + 1])),
      )
    }
    paint_triangles(ctx.state, dest.target, vertices, dest.blend, dest.clip)
  }
  return true
}

const linear_function = (source) => {
  const p1 = { x: source.p1.x / FIXED, y: source.p1.y / FIXED }
  const p2 = { x: source.p2.x / FIXED, y: source.p2.y / FIXED }
  const dx = p2.x - p1.x
  const dy = p2.y - p1.y
  const length = dx * dx + dy * dy
  return (x, y) => (length === 0 ? 0 : ((x - p1.x) * dx + (y - p1.y) * dy) / length)
}

const breakpoints = (source, minT, maxT, repeat) => {
  const stops = (source.stops ?? []).map((stop) => stop.x / FIXED)
  const values = new Set([minT, maxT])
  const push = (value) => {
    if (value > minT && value < maxT) values.add(value)
  }
  if (repeat === REPEAT.Normal) {
    for (let k = Math.ceil(minT); k <= Math.floor(maxT); k++) push(k)
    for (let k = Math.floor(minT) - 1; k <= Math.ceil(maxT); k++) for (const stop of stops) push(k + stop)
  } else if (repeat === REPEAT.Reflect) {
    for (let k = Math.ceil(minT); k <= Math.floor(maxT); k++) push(k)
    for (let k = Math.floor(minT / 2) * 2 - 2; k <= maxT + 2; k += 2) {
      for (const stop of stops) {
        push(k + stop)
        push(k + 2 - stop)
      }
    }
  } else {
    push(0)
    push(1)
    for (const stop of stops) push(stop)
  }
  return [...values].sort((left, right) => left - right)
}

const clip_polygon = (polygon, value) => {
  const out = []
  for (let index = 0; index < polygon.length; index++) {
    const a = polygon[index]
    const b = polygon[(index + 1) % polygon.length]
    const fa = value(a)
    const fb = value(b)
    const insideA = fa >= 0
    const insideB = fb >= 0
    if (insideA) out.push(a)
    if (insideA !== insideB) {
      const t = fa / (fa - fb)
      out.push({ x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t })
    }
  }
  return out
}

const band_mapper = (repeat, mid) => {
  if (repeat === REPEAT.Normal) {
    const base = Math.floor(mid)
    return (t) => t - base
  }
  if (repeat === REPEAT.Reflect) {
    const phase = ((mid % 2) + 2) % 2
    if (phase <= 1) {
      const base = mid - phase
      return (t) => t - base
    }
    return (t) => mid + (2 - phase) - t
  }
  return (t) => t
}

const gradient_vertex = (point, color) => ({
  x: point.x,
  y: point.y,
  r: color.red / 0xffff,
  g: color.green / 0xffff,
  b: color.blue / 0xffff,
  a: color.alpha / 0xffff,
})
