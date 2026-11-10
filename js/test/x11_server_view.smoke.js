// view — the logical coordinate space magnify mode exposes to clients.

import { test, assert } from 'test:runner'
import { apply_view, create_view, identity_view } from 'rt:x11/server/view.js'
import { test_state } from './x11_server_harness.js'

const screen = (physicalWidth, physicalHeight, milli) =>
  create_view({ physicalWidth, physicalHeight, milli, active: true })

await test('an identity view is inactive and unscaled', () => {
  assert.deepEqual(identity_view(), { active: false, scale: 1 })
})

await test('an inactive view keeps the physical size and maps trivially', () => {
  const view = create_view({ physicalWidth: 1920, physicalHeight: 1080 })
  assert.equal(view.active, false)
  assert.equal(view.scale, 1)
  assert.equal(view.width, 1920)
  assert.equal(view.height, 1080)
  assert.deepEqual(view.toLogical(1024, 768), { x: 1024, y: 768 })
  assert.deepEqual(view.rect({ x: 3, y: 4, width: 5, height: 6 }), { x: 3, y: 4, width: 5, height: 6 })
})

await test('1.5x halves into a logical 1280x720 screen', () => {
  const view = screen(1920, 1080, 1500)
  assert.equal(view.active, true)
  assert.equal(view.scale, 1.5)
  assert.equal(view.width, 1280)
  assert.equal(view.height, 720)
})

await test('2x rounds odd physical sizes to the nearest logical pixel', () => {
  const view = screen(1921, 1081, 2000)
  assert.equal(view.scale, 2)
  assert.equal(view.width, 961)
  assert.equal(view.height, 541)
})

await test('rect maps a logical rectangle to physical pixels', () => {
  const view = screen(1920, 1080, 1500)
  assert.deepEqual(view.rect({ x: 10, y: 20, width: 100, height: 50 }), { x: 15, y: 30, width: 150, height: 75 })
})

await test('rect rounds fractional physical edges', () => {
  const view = screen(1920, 1080, 1500)
  assert.deepEqual(view.rect({ x: 1, y: 1, width: 3, height: 3 }), { x: 2, y: 2, width: 5, height: 5 })
})

await test('the logical and physical mappings round-trip within one logical pixel', () => {
  const view = screen(1920, 1080, 1500)
  for (const x of [0, 1, 7, 100, 639, 1279]) {
    for (const y of [0, 3, 41, 359, 719]) {
      const physical = view.toPhysical(x, y)
      const logical = view.toLogical(physical.x, physical.y)
      assert.ok(Math.abs(logical.x - x) <= 1, `x ${x} round-trips`)
      assert.ok(Math.abs(logical.y - y) <= 1, `y ${y} round-trips`)
    }
  }
})

await test('a tiny milli clamps to half scale', () => {
  const view = screen(1920, 1080, 100)
  assert.equal(view.scale, 0.5)
  assert.equal(view.width, 3840)
})

await test('a huge milli clamps to four times scale', () => {
  const view = screen(1920, 1080, 5000)
  assert.equal(view.scale, 4)
  assert.equal(view.width, 480)
  assert.equal(view.height, 270)
})

await test('a non-positive or non-finite milli falls back to identity', () => {
  for (const milli of [0, -1, NaN, Infinity, 1000000]) {
    const view = screen(1920, 1080, milli)
    assert.equal(view.active, false, `${milli} is not a usable scale`)
    assert.equal(view.scale, 1)
  }
})

await test('apply_view with magnify off keeps the identity even with a scale', () => {
  const state = { config: { magnify: false }, scale: { milli: 1500 } }
  const view = apply_view(state, { width: 1920, height: 1080 })
  assert.equal(view.active, false)
  assert.deepEqual(state.view, identity_view())
})

await test('apply_view with magnify on builds the view from the live scale', () => {
  const state = { config: { magnify: true }, scale: { milli: 1500 } }
  const view = apply_view(state, { width: 1920, height: 1080 })
  assert.equal(view.active, true)
  assert.equal(view.scale, 1.5)
  assert.equal(view.width, 1280)
  assert.equal(view.height, 720)
})

await test('apply_view without a live scale defaults to 1x', () => {
  const state = { config: { magnify: true } }
  const view = apply_view(state, { width: 800, height: 600 })
  assert.equal(view.active, true)
  assert.equal(view.scale, 1)
  assert.equal(view.width, 800)
})

await test('a state built with magnify off has an inactive view', () => {
  const state = test_state({ width: 1920, height: 1080, config: { magnify: false } })
  assert.equal(state.view.active, false)
})

await test('a state built with magnify on starts active', () => {
  const state = test_state({ width: 1920, height: 1080, config: { magnify: true } })
  assert.equal(state.view.active, true)
  assert.equal(state.view.width, 1920)
})
