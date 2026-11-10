// Smoke test for the zero-copy message bus (rt:bus): one copy on publish, a
// view over the shared arena per subscriber, delivery on the tick.
//
// Runs on jsrex through `test:runner`.

import { test, assert } from 'test:runner'
import { effect } from '../rt/signals.js'
import { busArena, publish, stats, subscribe, unsubscribe } from '../rt/bus.js'

const until = async (ready) => {
  const deadline = Date.now() + 2000
  while (!ready() && Date.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 5))
  return ready()
}

test('an arrival is a view over the shared arena', async () => {
  const arrivals = subscribe('smoke:bus')
  const seen = []
  const stop = effect(() => {
    for (const view of arrivals.value) seen.push({ shared: view.buffer === busArena(), text: new TextDecoder().decode(view) })
  })

  assert.equal(publish('smoke:bus', 'hello bus'), 1, 'one subscriber reached')
  const arrived = await until(() => seen.length > 0)

  unsubscribe('smoke:bus')
  stop()

  assert.ok(arrived, 'the arrival lands on a tick')
  assert.equal(seen[0].text, 'hello bus')
  assert.ok(seen[0].shared, 'the view aliases the bus arena')
})

test('payload bytes are exact and oversized frames are rejected', async () => {
  const arrivals = subscribe('smoke:bus:bytes')
  const seen = []
  const stop = effect(() => {
    for (const view of arrivals.value) seen.push(Array.from(view))
  })

  publish('smoke:bus:bytes', new Uint8Array([1, 2, 3, 4]).subarray(1, 3))
  const arrived = await until(() => seen.length > 0)

  unsubscribe('smoke:bus:bytes')
  stop()

  assert.ok(arrived, 'the subarray arrives')
  assert.deepEqual(seen[0], [2, 3], 'a typed-array view keeps its range')
  assert.throws(() => publish('smoke:bus:nobody', new Uint8Array(1_048_577)), RangeError)
})

test('stats describe the segment', () => {
  const shown = stats()
  assert.equal(typeof shown.published, 'number')
  assert.equal(typeof shown.freeBlocks, 'number')
  assert.equal(shown.maxPayload, 1_048_576)
})

test('publishing with no subscriber reaches nobody', () => {
  assert.equal(publish('smoke:bus:unheard', 'nobody'), 0)
})
