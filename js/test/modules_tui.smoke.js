import { test, assert } from 'test:runner'
import { bar, bytes, duration, percent, rate } from '../rt/cli/modules/bar.js'
import { SpeedFilter, eta } from '../rt/cli/modules/kalman.js'
import { frame } from '../rt/cli/modules/tui.js'

await test('the filter converges on a steady rate', () => {
  const filter = new SpeedFilter()
  for (let index = 0; index < 80; index += 1) filter.update(1024 * 1024, 0.1)
  assert.ok(Math.abs(filter.speed - 1024 * 1024) < 1024 * 1024 * 0.2, String(filter.speed))
})

await test('the filter does not collapse on a single stall', () => {
  const filter = new SpeedFilter()
  for (let index = 0; index < 80; index += 1) filter.update(2 * 1024 * 1024, 0.1)
  const before = filter.speed
  filter.update(0, 0.1)
  assert.ok(filter.speed > before * 0.5, `${before} -> ${filter.speed}`)
})

await test('eta is infinite without a speed', () => {
  assert.equal(eta(100, 0), Infinity)
  assert.ok(Math.abs(eta(1024, 1024) - 1) < 1e-9)
})

await test('bars fill to the rounded cell', () => {
  assert.equal(bar(0, 8), '░░░░░░░░')
  assert.equal(bar(1, 8), '████████')
  assert.equal(bar(0.5, 8), '████░░░░')
})

await test('sizes and durations read cleanly', () => {
  assert.equal(bytes(1024 * 1024), '1.0 MiB')
  assert.equal(duration(75), '1m15s')
  assert.equal(percent(0.42), '42%')
  assert.equal(rate(0), '—')
})

await test('the dashboard frame carries bars and an ETA', () => {
  const filter = new SpeedFilter()
  filter.update(1024, 0.1)
  const states = [
    { entry: { specifier: 'rt:a' }, received: 512, total: 1024, done: false, error: null, filter },
    { entry: { specifier: 'rt:b' }, received: 1024, total: 1024, done: true, error: null, filter },
  ]
  const aggregate = new SpeedFilter()
  aggregate.update(1024, 0.1)
  const text = frame(states, aggregate, 100, 20)
  assert.ok(text.includes('jsrex modules'))
  assert.ok(text.includes('rt:a'))
  assert.ok(text.includes('█'))
  assert.ok(text.includes('ETA'))
})
