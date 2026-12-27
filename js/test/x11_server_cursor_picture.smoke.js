// core/cursor — RENDER picture cursors are drawn from their source picture.

import { test, assert } from 'test:runner'
import { apply_cursor } from 'rt:x11/server/core/cursor.js'

const state_with = (source) => {
  const calls = []
  const state = {
    resources: new Map(source === null ? [] : [[5, source]]),
    hooks: {
      cursor: {
        set_cursor: (_s, name) => (calls.push(['set', name]), null),
        cursor_from_pixmaps: async (_s, src, mask, fore, back, x, y) => (
          calls.push(['from', src, mask, x, y]), null
        ),
      },
    },
  }
  return { state, calls }
}

await test('a picture cursor is rendered from its RENDER picture source', async () => {
  const { state, calls } = state_with({ type: 'picture', drawable: 7, depth: 32, width: 16, height: 16 })
  await apply_cursor(state, { type: 'cursor', kind: 'picture', id: 9, source: 5, x: 3, y: 4 })
  assert.equal(state.cursor.id, 9)
  assert.equal(state.cursor.sourceId, 9)
  assert.equal(calls.length, 1)
  assert.equal(calls[0][0], 'from')
  assert.equal(calls[0][1].drawable, 7)
  assert.equal(calls[0][2], null)
  assert.equal(calls[0][3], 3)
  assert.equal(calls[0][4], 4)
})

await test('a picture cursor with a missing source falls back to the default cursor', async () => {
  const { state, calls } = state_with(null)
  await apply_cursor(state, { type: 'cursor', kind: 'picture', id: 9, source: 5, x: 0, y: 0 })
  assert.deepEqual(calls, [['set', 'default']])
})
