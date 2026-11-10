import { test, assert } from 'test:runner'
import { delay_for, initial, step } from '../rt/cells/replicate-core.js'


const bytes_of = (seq) => Uint8Array.of(seq)

const segment = (seq, extra = {}) => ({
  bytes: bytes_of(seq),
  fromSeq: 0,
  seq,
  cv: seq,
  count: 1,
  snapshotRequired: false,
  ...extra,
})

const shipping = (target = 3) => {
  const [requested] = step(initial(0), { type: 'flush', target })
  const [sending] = step(requested, { type: 'exported', segment: segment(target) })
  return sending
}

await test('export, send and ack advance the cursor and settle the target', () => {
  const [requested, exported] = step(initial(0), { type: 'flush', target: 3 })
  assert.equal(requested.phase, 'exporting')
  assert.equal(requested.target, 3)
  assert.deepEqual(exported, [{ type: 'export', from: 0 }])

  const [sending, sent] = step(requested, { type: 'exported', segment: segment(3) })
  assert.equal(sending.phase, 'sending')
  assert.deepEqual(sent, [{ type: 'send', bytes: bytes_of(3) }])

  const [done, settled] = step(sending, { type: 'acked' })
  assert.equal(done.cursor, 3)
  assert.equal(done.phase, 'idle')
  assert.equal(done.target, null)
  assert.equal(done.attempts, 0)
  assert.deepEqual(settled, [{ type: 'settle', cursor: 3 }])
})

await test('a duplicate ack and an empty segment are no-ops', () => {
  const settled = { ...initial(3), phase: 'idle' }
  const [afterAck, ackEffects] = step(settled, { type: 'acked' })
  assert.deepEqual(afterAck, settled)
  assert.deepEqual(ackEffects, [])

  const [requested] = step(initial(1), { type: 'flush', target: 4 })
  const [empty, emptyEffects] = step(requested, {
    type: 'exported',
    segment: segment(1, { bytes: new Uint8Array(0) }),
  })
  assert.equal(empty.cursor, 1)
  assert.equal(empty.phase, 'idle')
  assert.deepEqual(emptyEffects, [])

  const [duplicate, duplicateEffects] = step(requested, { type: 'exported', segment: segment(1) })
  assert.equal(duplicate.cursor, 1)
  assert.deepEqual(duplicateEffects, [])
})

await test('snapshotRequired requests a snapshot and resumes after snapshot.seq', () => {
  const [requested] = step(initial(0), { type: 'flush', target: 5 })
  const [awaiting, snapshotEffects] = step(requested, {
    type: 'exported',
    segment: segment(5, { bytes: new Uint8Array(0), snapshotRequired: true }),
  })
  assert.equal(awaiting.phase, 'exporting')
  assert.deepEqual(snapshotEffects, [{ type: 'snapshot' }])

  const snapshot = { bytes: bytes_of(5), seq: 5, cv: 5, epoch: 1 }
  const [sending, sendEffects] = step(awaiting, { type: 'snapshot', snapshot })
  assert.equal(sending.phase, 'sending')
  assert.deepEqual(sendEffects, [{ type: 'send', bytes: snapshot.bytes }])

  const [done, settled] = step(sending, { type: 'acked' })
  assert.equal(done.cursor, 5)
  assert.equal(done.target, null)
  assert.deepEqual(settled, [{ type: 'settle', cursor: 5 }])

  const [resumed, resumedEffects] = step(done, { type: 'flush', target: 7 })
  assert.equal(resumed.phase, 'exporting')
  assert.deepEqual(resumedEffects, [{ type: 'export', from: 5 }])
})

await test('a retryable failure increments attempts and a later ack recovers', () => {
  const [waiting, retries] = step(shipping(3), { type: 'failed', error: new Error('busy'), retryable: true })
  assert.equal(waiting.attempts, 1)
  assert.equal(waiting.phase, 'waiting')
  assert.equal(retries.length, 1)
  assert.equal(retries[0].type, 'retry')
  assert.ok(retries[0].delay > 0)

  const [retrying, retryEffects] = step(waiting, { type: 'tick' })
  assert.equal(retrying.phase, 'exporting')
  assert.deepEqual(retryEffects, [{ type: 'export', from: 0 }])

  const [sending] = step(retrying, { type: 'exported', segment: segment(3) })
  const [done, settled] = step(sending, { type: 'acked' })
  assert.equal(done.cursor, 3)
  assert.equal(done.attempts, 0)
  assert.deepEqual(settled, [{ type: 'settle', cursor: 3 }])
})

await test('a final retryable failure rejects the waiter but keeps retrying', () => {
  const error = new Error('exhausted')
  const [waiting, effects] = step(shipping(3), { type: 'failed', error, retryable: true, final: true })
  assert.equal(waiting.closed, false)
  assert.equal(waiting.target, null)
  assert.equal(waiting.phase, 'waiting')
  assert.deepEqual(effects.map((effect) => effect.type), ['reject', 'retry'])
  assert.equal(effects[0].error, error)

  const [retrying, retryEffects] = step(waiting, { type: 'tick' })
  assert.equal(retrying.phase, 'exporting')
  assert.deepEqual(retryEffects, [{ type: 'export', from: 0 }])
})

await test('a non-retryable failure rejects and closes', () => {
  const error = new Error('rejected')
  const [closed, effects] = step(shipping(3), { type: 'failed', error, retryable: false })
  assert.equal(closed.closed, true)
  assert.equal(closed.error, error)
  assert.deepEqual(effects, [{ type: 'reject', error }])

  const [inert, more] = step(closed, { type: 'tick' })
  assert.equal(inert, closed)
  assert.deepEqual(more, [])
})

await test('close rejects a pending flush and makes later steps inert', () => {
  const [requested] = step(initial(0), { type: 'flush', target: 3 })
  const [closed, effects] = step(requested, { type: 'close' })
  assert.equal(closed.closed, true)
  assert.equal(closed.target, null)
  assert.equal(closed.cursor, 0)
  assert.equal(effects.length, 1)
  assert.equal(effects[0].type, 'reject')
  assert.match(effects[0].error.message, /replicator closed/)

  assert.deepEqual(step(closed, { type: 'flush', target: 9 }), [closed, []])
  assert.deepEqual(step(closed, { type: 'close' }), [closed, []])
})

await test('a flush with no work emits nothing', () => {
  const idle = initial(3)
  assert.deepEqual(step(idle, { type: 'flush', target: 3 }), [idle, []])
  assert.deepEqual(step(idle, { type: 'flush', target: 1 }), [idle, []])
  assert.deepEqual(step(idle, { type: 'tick' }), [idle, []])
})

await test('jitter is deterministic for a given random input', () => {
  const policy = { baseMs: 100, maxMs: 1000 }
  assert.equal(delay_for(1, policy, 0), 50)
  assert.equal(delay_for(1, policy, 0.5), 75)
  assert.equal(delay_for(1, policy, 0.5), delay_for(1, policy, 0.5))
  assert.equal(delay_for(2, policy, 0.5), 150)
  assert.equal(delay_for(9, policy, 0.5), 750)
  assert.ok(delay_for(1, policy, 0) <= delay_for(1, policy, 0.999))
  assert.ok(delay_for(1, policy, 0.999) < 100)
})

const random_of = (seed) => () => {
  seed = (seed * 1664525 + 1013904223) >>> 0
  return seed / 2 ** 32
}

const fault = (state, random) => {
  const roll = random()
  if (roll < 0.25) return { type: 'flush', target: state.cursor + 1 + Math.floor(random() * 3) }
  if (roll < 0.45) return { type: 'exported', segment: segment(state.cursor + 1) }
  if (roll < 0.6) return { type: 'acked' }
  if (roll < 0.75) return { type: 'failed', error: new Error('busy'), retryable: true }
  if (roll < 0.82) return { type: 'failed', error: new Error('busy'), retryable: true, final: true }
  if (roll < 0.9) return { type: 'tick' }
  return { type: 'exported', segment: segment(state.cursor, { bytes: new Uint8Array(0) }) }
}

await test('seeded drop, duplicate and delay schedules keep the cursor monotonic', () => {
  for (let seed = 1; seed <= 200; seed += 1) {
    const random = random_of(seed)
    let state = initial(0)
    for (let step_index = 0; step_index < 200; step_index += 1) {
      const event = fault(state, random)
      const [next] = step(state, event)
      assert.ok(next.cursor >= state.cursor, `seed ${seed}: cursor moved backwards`)
      if (next.cursor !== state.cursor) {
        assert.equal(event.type, 'acked')
        assert.equal(next.cursor, state.pending?.seq)
      }
      if (next.pending) assert.ok(next.pending.seq > next.cursor)
      if (state.closed) assert.deepEqual(next, state)
      state = next
    }
  }
})

await test('step leaves its input untouched', () => {
  const start = Object.freeze(initial(0))
  const [next, effects] = step(start, { type: 'flush', target: 2 })
  assert.notEqual(next, start)
  assert.equal(start.target, null)
  assert.equal(start.phase, 'idle')
  assert.deepEqual(effects, [{ type: 'export', from: 0 }])
})
