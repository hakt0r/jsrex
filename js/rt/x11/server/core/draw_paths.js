// core/draw_paths — points, lines, segments, rectangles, arcs and polygons.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { mark_damage } from '../damage.js'

const render = (state) => state.hooks.render

const bounds_of_points = (points) => {
  if (points.length === 0) return { x: 0, y: 0, width: 0, height: 0 }
  let left = Infinity
  let top = Infinity
  let right = -Infinity
  let bottom = -Infinity
  for (const point of points) {
    left = Math.min(left, point.x)
    top = Math.min(top, point.y)
    right = Math.max(right, point.x)
    bottom = Math.max(bottom, point.y)
  }
  return { x: left, y: top, width: right - left + 1, height: bottom - top + 1 }
}

const bounds_of_arcs = (arcs) => {
  if (arcs.length === 0) return { x: 0, y: 0, width: 0, height: 0 }
  let left = Infinity
  let top = Infinity
  let right = -Infinity
  let bottom = -Infinity
  for (const arc of arcs) {
    left = Math.min(left, arc.x)
    top = Math.min(top, arc.y)
    right = Math.max(right, arc.x + arc.width)
    bottom = Math.max(bottom, arc.y + arc.height)
  }
  return { x: left, y: top, width: right - left, height: bottom - top }
}

const resolve = (ctx, drawableId, gcId) => {
  const drawable = ctx.res(drawableId, 'drawable')
  if (drawable === null) return { error: ctx.error(ERROR.Drawable, drawableId) }
  const gc = ctx.res(gcId, 'gc')
  if (gc === null) return { error: ctx.error(ERROR.GContext, gcId) }
  return { drawable, gc }
}

const emit = (ctx, settled, bounds, paint) => {
  mark_damage(ctx.state, settled.drawable.id, bounds.x, bounds.y, bounds.width, bounds.height)
  paint(ctx.state, settled.drawable, settled.gc)
  return null
}

const read_points = (r) => {
  const points = []
  while (r.remaining >= 4) points.push({ x: r.i16(), y: r.i16() })
  return points
}

const previous_points = (points) => {
  let x = 0
  let y = 0
  return points.map((point) => {
    x += point.x
    y += point.y
    return { x, y }
  })
}

const oriented = (points, coordinateMode) =>
  coordinateMode === 1 ? previous_points(points) : points

const poly_point = (ctx) => {
  const r = ctx.req.r
  const coordinateMode = ctx.req.data
  const drawableId = r.u32()
  const gcId = r.u32()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const points = oriented(read_points(r), coordinateMode)
  return emit(ctx, settled, bounds_of_points(points), (state, drawable, gc) => render(state).paint_points(state, drawable, gc, points))
}

const poly_line = (ctx) => {
  const r = ctx.req.r
  const coordinateMode = ctx.req.data
  const drawableId = r.u32()
  const gcId = r.u32()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const points = oriented(read_points(r), coordinateMode)
  return emit(ctx, settled, bounds_of_points(points), (state, drawable, gc) => render(state).paint_lines(state, drawable, gc, points))
}

const poly_segment = (ctx) => {
  const r = ctx.req.r
  const drawableId = r.u32()
  const gcId = r.u32()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const segments = []
  while (r.remaining >= 8) {
    segments.push({ x1: r.i16(), y1: r.i16(), x2: r.i16(), y2: r.i16() })
  }
  const points = segments.flatMap((s) => [{ x: s.x1, y: s.y1 }, { x: s.x2, y: s.y2 }])
  return emit(ctx, settled, bounds_of_points(points), (state, drawable, gc) => {
    for (const segment of segments) {
      render(state).paint_lines(state, drawable, gc, [{ x: segment.x1, y: segment.y1 }, { x: segment.x2, y: segment.y2 }])
    }
  })
}

const poly_rectangle = (ctx) => {
  const r = ctx.req.r
  const drawableId = r.u32()
  const gcId = r.u32()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const rectangles = []
  while (r.remaining >= 8) rectangles.push({ x: r.i16(), y: r.i16(), width: r.u16(), height: r.u16() })
  return emit(ctx, settled, bounds_of_arcs(rectangles), (state, drawable, gc) => render(state).paint_rects(state, drawable, gc, rectangles, false))
}

const poly_arc = (ctx) => {
  const r = ctx.req.r
  const drawableId = r.u32()
  const gcId = r.u32()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const arcs = []
  while (r.remaining >= 12) {
    arcs.push({ x: r.i16(), y: r.i16(), width: r.u16(), height: r.u16(), angle1: r.i16(), angle2: r.i16() })
  }
  return emit(ctx, settled, bounds_of_arcs(arcs), (state, drawable, gc) => render(state).paint_arcs(state, drawable, gc, arcs, false))
}

const fill_poly = (ctx) => {
  const r = ctx.req.r
  const shape = ctx.req.data
  const drawableId = r.u32()
  const gcId = r.u32()
  const coordinateMode = r.u8()
  r.pad(3)
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const points = oriented(read_points(r), coordinateMode)
  return emit(ctx, settled, bounds_of_points(points), (state, drawable, gc) => render(state).paint_poly(state, drawable, gc, points, gc.values.fillRule))
}

const poly_fill_rectangle = (ctx) => {
  const r = ctx.req.r
  const drawableId = r.u32()
  const gcId = r.u32()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const rectangles = []
  while (r.remaining >= 8) rectangles.push({ x: r.i16(), y: r.i16(), width: r.u16(), height: r.u16() })
  return emit(ctx, settled, bounds_of_arcs(rectangles), (state, drawable, gc) => render(state).paint_rects(state, drawable, gc, rectangles, true))
}

const poly_fill_arc = (ctx) => {
  const r = ctx.req.r
  const drawableId = r.u32()
  const gcId = r.u32()
  const settled = resolve(ctx, drawableId, gcId)
  if (settled.error !== undefined) return settled.error
  const arcs = []
  while (r.remaining >= 12) {
    arcs.push({ x: r.i16(), y: r.i16(), width: r.u16(), height: r.u16(), angle1: r.i16(), angle2: r.i16() })
  }
  return emit(ctx, settled, bounds_of_arcs(arcs), (state, drawable, gc) => render(state).paint_arcs(state, drawable, gc, arcs, true))
}

export const DRAW_PATH_HANDLERS = {
  [CORE.PolyPoint]: poly_point,
  [CORE.PolyLine]: poly_line,
  [CORE.PolySegment]: poly_segment,
  [CORE.PolyRectangle]: poly_rectangle,
  [CORE.PolyArc]: poly_arc,
  [CORE.FillPoly]: fill_poly,
  [CORE.PolyFillRectangle]: poly_fill_rectangle,
  [CORE.PolyFillArc]: poly_fill_arc,
}
