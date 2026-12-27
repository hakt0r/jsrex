// core draw paths — CoordinateMode Previous accumulates deltas.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import {
  create_client, receive, setup_request, take_output, test_state, request, u16, u32, i16,
} from './x11_server_harness.js'

const WINDOW = 0x200010
const GC = 0x200011

const open = () => {
  const state = test_state({ config: { noauth: true } })
  const calls = { lines: [], points: [], polys: [] }
  state.hooks.render.paint_lines = (_s, _d, _gc, points) => (calls.lines.push(points), null)
  state.hooks.render.paint_points = (_s, _d, _gc, points) => (calls.points.push(points), null)
  state.hooks.render.paint_poly = (_s, _d, _gc, points) => (calls.polys.push(points), null)
  const client = create_client(state, 0, 'test')
  receive(state, client, setup_request())
  take_output(client)
  receive(state, client, request(CORE.CreateWindow, 0, [
    ...u32(WINDOW), ...u32(state.screen.root), ...i16(0), ...i16(0), ...u16(16), ...u16(16),
    ...u16(0), ...u16(1), ...u32(0), ...u32(0),
  ]))
  receive(state, client, request(CORE.CreateGC, 0, [...u32(GC), ...u32(WINDOW), ...u32(0)]))
  return { state, client, calls }
}

const points_body = (points) => points.flatMap((point) => [...i16(point.x), ...i16(point.y)])

const polyline = (data, points) => request(CORE.PolyLine, data, [...u32(WINDOW), ...u32(GC), ...points_body(points)])

await test('a Previous-mode PolyLine turns deltas into absolute points', () => {
  const { state, client, calls } = open()
  const deltas = [{ x: 8, y: 8 }, { x: 8, y: 0 }, { x: 0, y: 18 }, { x: -8, y: 0 }, { x: 0, y: -18 }]
  receive(state, client, polyline(1, deltas))
  assert.equal(calls.lines.length, 1)
  assert.deepEqual(calls.lines[0], [
    { x: 8, y: 8 }, { x: 16, y: 8 }, { x: 16, y: 26 }, { x: 8, y: 26 }, { x: 8, y: 8 },
  ])
})

await test('an Origin-mode PolyLine keeps its absolute points', () => {
  const { state, client, calls } = open()
  const absolute = [{ x: 8, y: 8 }, { x: 16, y: 8 }, { x: 16, y: 26 }]
  receive(state, client, polyline(0, absolute))
  assert.deepEqual(calls.lines[0], absolute)
})

await test('Previous-mode PolyPoint and FillPoly also accumulate deltas', () => {
  const { state, client, calls } = open()
  const poly_point = request(CORE.PolyPoint, 1, [...u32(WINDOW), ...u32(GC), ...points_body([{ x: 5, y: 5 }, { x: 2, y: 3 }])])
  receive(state, client, poly_point)
  assert.deepEqual(calls.points[0], [{ x: 5, y: 5 }, { x: 7, y: 8 }])
  const fill_poly = request(CORE.FillPoly, 0, [
    ...u32(WINDOW), ...u32(GC), 1, 0, 0, 0, ...points_body([{ x: 4, y: 4 }, { x: 6, y: 0 }, { x: 0, y: 6 }]),
  ])
  receive(state, client, fill_poly)
  assert.deepEqual(calls.polys[0], [{ x: 4, y: 4 }, { x: 10, y: 4 }, { x: 10, y: 10 }])
})
