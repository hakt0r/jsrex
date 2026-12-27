// core/cursor — CreateCursor snapshots pixels before the client frees its
// pixmap, and XFixes cursor names follow Xorg's replace-by-name semantics.

import { test, assert } from 'test:runner'
import { CORE } from 'rt:x11/server/protocol/opcodes.js'
import { reader } from 'rt:x11/server/protocol/reader.js'
import { CURSOR_HANDLERS, apply_cursor, refresh_cursor } from 'rt:x11/server/core/cursor.js'
import {
  active_cursor_name,
  change_cursor,
  change_cursor_by_name,
  set_cursor_name,
} from '../rt/x11/server/ext/xfixes-cursor.js'

const u16 = (value) => [value & 0xff, (value >>> 8) & 0xff]
const u32 = (value) => [value & 0xff, (value >>> 8) & 0xff, (value >>> 16) & 0xff, (value >>> 24) & 0xff]
const enc = (name) => [...new TextEncoder().encode(name)]

const resource = (state, id, record) => {
  state.resources.set(id, { id, ...record })
}

const ctx_of = (state, bytes) => ({
  state,
  client: { id: 1, base: 0x400000, mask: 0x1fffff },
  req: { r: reader(bytes) },
  res: (id, type) => {
    const record = state.resources.get(id) ?? null
    return record !== null && record.type === type ? record : null
  },
  error: (code, value) => ({ error: code, value }),
})

const create_ctx = (state, bytes) => ctx_of(state, bytes)

await test('CreateCursor starts a pixel snapshot into the new cursor record', () => {
  const calls = []
  const state = {
    resources: new Map(),
    hooks: {
      cursor: {
        cursor_from_pixmaps: async (_s, source, mask, fore, back, x, y, into) => {
          calls.push({ source, mask, fore, back, x, y, into })
          into.snapshot = Promise.resolve()
          return null
        },
      },
    },
  }
  resource(state, 5, { type: 'pixmap', width: 8, height: 8, depth: 32 })
  const body = [
    ...u32(0x400010), ...u32(5), ...u32(0),
    ...u16(0xffff), ...u16(0), ...u16(0),
    ...u16(0), ...u16(0), ...u16(0), ...u16(3), ...u16(4),
  ]
  assert.equal(CURSOR_HANDLERS[CORE.CreateCursor](create_ctx(state, Uint8Array.from(body))), null)
  const cursor = state.resources.get(0x400010)
  assert.equal(cursor.kind, 'pixmap', 'the cursor resource is created')
  assert.equal(cursor.x, 3, 'the hotspot x is stored')
  assert.equal(cursor.y, 4, 'the hotspot y is stored')
  assert.equal(calls.length, 1, 'the snapshot starts during CreateCursor')
  assert.equal(calls[0].source, state.resources.get(5), 'the snapshot reads the source pixmap now')
  assert.equal(calls[0].mask, null, 'a zero mask is passed as none')
  assert.deepEqual(calls[0].fore, { r: 255, g: 0, b: 0, a: 255 }, 'foreground colour converted from 16-bit')
  assert.equal(calls[0].x, 3, 'hotspot x reaches the backend snapshot')
  assert.equal(calls[0].into, cursor, 'the snapshot writes into the cursor record')
  assert.ok(cursor.snapshot instanceof Promise, 'the pending snapshot is retained')
})

await test('a snapshotted cursor activates its stored pixels without the freed source', async () => {
  const calls = []
  const state = {
    resources: new Map(),
    hooks: {
      cursor: {
        set_cursor: (_s, name) => (calls.push(['set', name]), null),
        cursor_from_pixmaps: async (...args) => (calls.push(['from', ...args]), null),
      },
    },
  }
  const pixels = Uint8Array.from([0, 0, 0, 0, 1, 2, 3, 4])
  resource(state, 9, {
    type: 'cursor', kind: 'picture', source: 5, snapshot: Promise.resolve(pixels), pixels,
    width: 2, height: 2, hotspotX: 1, hotspotY: 0,
  })
  await apply_cursor(state, state.resources.get(9))
  assert.equal(state.cursor.id, 9, 'the cursor becomes active')
  assert.equal(state.cursor.sourceId, 9, 'the active cursor tracks the record')
  assert.equal(calls.length, 1, 'activation uses the stored snapshot')
  assert.equal(calls[0][0], 'from', 'the backend activates through cursor_from_pixmaps')
  assert.equal(calls[0][2], state.resources.get(9), 'the record itself is the snapshot source')
  assert.equal(calls[0][6], 1, 'the stored hotspot x is used')
  assert.equal(calls[0][7], 0, 'the stored hotspot y is used')
})

await test('a snapshot that captured no pixels falls back to the default arrow', async () => {
  const calls = []
  const state = {
    resources: new Map(),
    hooks: {
      cursor: {
        set_cursor: (target, name) => {
          target.cursor = { ...target.cursor, name }
          calls.push(['set', name])
          return null
        },
        cursor_from_pixmaps: async () => { calls.push(['from']); return null },
      },
    },
  }
  resource(state, 9, { type: 'cursor', kind: 'picture', source: 5, snapshot: Promise.resolve(null) })
  await apply_cursor(state, state.resources.get(9))
  assert.deepEqual(calls, [['set', 'default']], 'the default shape is installed')
  assert.equal(state.cursor.name, 'default', 'the fallback is named')
  assert.equal(state.cursor.sourceId, 9, 'the active cursor still tracks the resource')
})

await test('refresh_cursor forces a reapply of the active cursor record', async () => {
  const calls = []
  const state = {
    resources: new Map(),
    pointerCursor: 9,
    cursor: { sourceId: 9, name: 'text' },
    hooks: {
      cursor: {
        set_cursor: (_s, name) => (calls.push(['set', name]), null),
        cursor_from_pixmaps: async (...args) => (calls.push(['from', ...args]), null),
      },
    },
  }
  resource(state, 9, { type: 'cursor', kind: 'glyph', sourceChar: 152 })
  await refresh_cursor(state, 9)
  assert.deepEqual(calls, [['set', 'text']], 'the same cursor id is applied again')
})

await test('XFixes ChangeCursor copies image fields and names into the destination', () => {
  const state = { resources: new Map(), hooks: { cursor: { set_cursor: () => null } } }
  resource(state, 1, { type: 'cursor', kind: 'glyph', sourceChar: 150, owner: 1 })
  resource(state, 2, { type: 'cursor', kind: 'glyph', sourceChar: 34, owner: 1 })
  const ctx = ctx_of(state, new Uint8Array(0))
  const packet = (id, text) => Uint8Array.from([
    ...u32(id), ...u16(text.length), ...u16(0), ...enc(text),
    ...new Array((4 - (text.length % 4)) % 4).fill(0),
  ])
  set_cursor_name(ctx, reader(packet(1, 'watch')))
  set_cursor_name(ctx, reader(packet(2, 'left_ptr')))
  const result = change_cursor(ctx, reader(Uint8Array.from([...u32(1), ...u32(2)])))
  assert.equal(result, null, 'ChangeCursor succeeds')
  assert.equal(state.resources.get(2).sourceChar, 150, 'the destination takes the source glyph')
  assert.equal(active_cursor_name({ ...state, cursor: { sourceId: 2 } }), 'watch', 'the source name moves')
  assert.equal(state.cursorNames.get(1), 'watch', 'the source record keeps its own name')
  assert.equal(state.resources.get(1).sourceChar, 150, 'the source record is untouched')
})

await test('XFixes ChangeCursorByName replaces every cursor with the matching name', () => {
  const state = { resources: new Map(), hooks: { cursor: { set_cursor: () => null } } }
  resource(state, 1, { type: 'cursor', kind: 'glyph', sourceChar: 150, owner: 1 })
  resource(state, 2, { type: 'cursor', kind: 'glyph', sourceChar: 34, owner: 1 })
  resource(state, 3, { type: 'cursor', kind: 'glyph', sourceChar: 152, owner: 1 })
  const ctx = ctx_of(state, new Uint8Array(0))
  const packet = (id, text) => Uint8Array.from([
    ...u32(id), ...u16(text.length), ...u16(0), ...enc(text),
    ...new Array((4 - (text.length % 4)) % 4).fill(0),
  ])
  set_cursor_name(ctx, reader(packet(1, 'watch')))
  set_cursor_name(ctx, reader(packet(2, 'left_ptr')))
  set_cursor_name(ctx, reader(packet(3, 'left_ptr')))
  const name = enc('left_ptr')
  const result = change_cursor_by_name(ctx, reader(Uint8Array.from([
    ...u32(1), ...u16(name.length), ...u16(0), ...name,
  ])))
  assert.equal(result, null, 'ChangeCursorByName succeeds')
  assert.equal(state.resources.get(2).sourceChar, 150, 'the first match takes the source image')
  assert.equal(state.resources.get(3).sourceChar, 150, 'the second match takes the source image')
  assert.equal(state.cursorNames.get(1), 'watch', 'the source keeps its own name')
  assert.equal(state.cursorNames.get(2), 'watch', 'the replaced cursor takes the source name')
  assert.equal(change_cursor_by_name(ctx, reader(packet(1, 'no_such'))), null, 'an unknown name is a no-op')
  assert.equal(state.cursorNames.get(1), 'watch', 'the source is not renamed')
})
