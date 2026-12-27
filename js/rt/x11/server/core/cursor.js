// core/cursor — cursor resources sourced from pixmaps, pictures or font glyphs.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { add_resource, client_owns, free_resource } from '../resources.js'

const cursor_hooks = (state) => state.hooks.cursor

const the_error = (error) => error

const GLYPH_SHAPES = new Map([
  [0, 'x_cursor'],
  [2, 'default'],
  [4, 's-resize'],
  [6, 'n-resize'],
  [12, 'sw-resize'],
  [14, 'se-resize'],
  [16, 's-resize'],
  [22, 'default'],
  [30, 'crosshair'],
  [32, 'crosshair'],
  [34, 'crosshair'],
  [36, 'crosshair'],
  [42, 'ew-resize'],
  [48, 'target'],
  [50, 'ew-resize'],
  [52, 'move'],
  [58, 'grab'],
  [60, 'pointer'],
  [64, 'default'],
  [68, 'default'],
  [70, 'w-resize'],
  [72, 'w-resize'],
  [76, 'nw-resize'],
  [78, 'sw-resize'],
  [84, 'default'],
  [88, 'not-allowed'],
  [90, 'crosshair'],
  [92, 'help'],
  [94, 'right_ptr'],
  [96, 'e-resize'],
  [98, 'e-resize'],
  [102, 'default'],
  [106, 's-resize'],
  [108, 'ew-resize'],
  [110, 'w-resize'],
  [112, 'e-resize'],
  [114, 'n-resize'],
  [116, 'ns-resize'],
  [120, 'nwse-resize'],
  [128, 'target'],
  [130, 'crosshair'],
  [132, 'default'],
  [134, 'nw-resize'],
  [136, 'ne-resize'],
  [138, 'n-resize'],
  [140, 'n-resize'],
  [144, 'nw-resize'],
  [148, 'ne-resize'],
  [150, 'wait'],
  [152, 'text'],
  [153, 'text'],
])

const right = (value) => Math.round((value / 65535) * 255)
const rgb = (color) => ({ r: right(color.red), g: right(color.green), b: right(color.blue), a: 255 })

const has_snapshot = (cursor) => cursor.pixels instanceof Uint8Array || cursor.snapshot !== undefined

const fallback_default = (state, cursor) => {
  cursor_hooks(state).set_cursor(state, 'default')
  state.cursor = { ...state.cursor, id: cursor.id, sourceId: cursor.id }
  return null
}

const snapshot_pixmaps = (state, cursor) => {
  const hooks = cursor_hooks(state)
  const source = state.resources.get(cursor.source) ?? null
  const mask = cursor.mask === 0 || cursor.mask === null || cursor.mask === undefined
    ? null
    : state.resources.get(cursor.mask) ?? null
  const start = hooks.cursor_from_pixmaps(state, source, mask, rgb(cursor.fore), rgb(cursor.back),
    cursor.x ?? 0, cursor.y ?? 0, cursor)
  return Promise.resolve(start).catch(the_error)
}

const install_snapshot = (state, cursor) => {
  const ready = cursor.snapshot ?? Promise.resolve(cursor.pixels)
  return Promise.resolve(ready).then((bytes) => {
    if (cursor.snapshot !== undefined && state.resources.get(cursor.id) !== cursor) return null
    if (state.pointerCursor !== undefined && state.pointerCursor !== cursor.id) return null
    if (bytes instanceof Uint8Array) cursor.pixels = bytes
    if (!(cursor.pixels instanceof Uint8Array)) return fallback_default(state, cursor)
    state.cursor = { ...cursor, id: cursor.id, sourceId: cursor.id }
    const x = cursor.hotspotX ?? cursor.x ?? 0
    const y = cursor.hotspotY ?? cursor.y ?? 0
    return cursor_hooks(state).cursor_from_pixmaps(state, cursor, null, null, null, x, y)
  }).catch(the_error)
}

const install_glyph = (state, cursor) => {
  cursor_hooks(state).set_cursor(state, GLYPH_SHAPES.get(cursor.sourceChar) ?? 'default')
  state.cursor = { ...state.cursor, id: cursor.id, sourceId: cursor.id }
  return null
}

const install_picture = (state, cursor) => {
  if (has_snapshot(cursor)) return install_snapshot(state, cursor)
  const source = state.resources.get(cursor.source) ?? null
  if (source === null || !(source.drawable > 0)) return fallback_default(state, cursor)
  state.cursor = { ...cursor, id: cursor.id, sourceId: cursor.id }
  return Promise.resolve(cursor_hooks(state).cursor_from_pixmaps(state, source, null, null, null,
    cursor.x ?? 0, cursor.y ?? 0)).catch(the_error)
}

const install_pixmaps = (state, cursor) => {
  if (has_snapshot(cursor)) return install_snapshot(state, cursor)
  const source = state.resources.get(cursor.source) ?? null
  const mask = cursor.mask === 0 || cursor.mask === null || cursor.mask === undefined
    ? null
    : state.resources.get(cursor.mask) ?? null
  state.cursor = { ...cursor, width: source?.width ?? 24, height: source?.height ?? 24 }
  return Promise.resolve(cursor_hooks(state).cursor_from_pixmaps(state, source, mask,
    rgb(cursor.fore), rgb(cursor.back), cursor.x ?? 0, cursor.y ?? 0)).catch(the_error)
}

export const apply_cursor = (state, cursor, force = false) => {
  if (cursor === null || cursor === undefined || cursor.type !== 'cursor') return null
  if (!force && state.cursor?.sourceId === cursor.id) return null
  if (cursor.kind === 'glyph') return install_glyph(state, cursor)
  if (cursor.kind === 'picture') return install_picture(state, cursor)
  if (cursor.kind === 'pixmap') return install_pixmaps(state, cursor)
  return null
}

export const refresh_cursor = (state, id) => {
  const cursor = state.resources.get(id) ?? null
  if (cursor === null || cursor.type !== 'cursor') return null
  if (state.pointerCursor !== undefined && state.pointerCursor !== id) return null
  return apply_cursor(state, cursor, true)
}

const create_cursor = (ctx) => {
  const { state, client } = ctx
  const r = ctx.req.r
  const id = r.u32()
  const source = r.u32()
  const mask = r.u32()
  const fore = { red: r.u16(), green: r.u16(), blue: r.u16() }
  const back = { red: r.u16(), green: r.u16(), blue: r.u16() }
  const x = r.u16()
  const y = r.u16()
  if (ctx.res(source, 'pixmap') === null) return ctx.error(ERROR.Pixmap, source)
  if (mask !== 0 && ctx.res(mask, 'pixmap') === null) return ctx.error(ERROR.Pixmap, mask)
  if (!client_owns(client, id) || state.resources.has(id)) return ctx.error(ERROR.IDChoice, id)
  const cursor = { type: 'cursor', kind: 'pixmap', source, mask, x, y, fore, back }
  add_resource(state, client, id, cursor)
  snapshot_pixmaps(state, cursor)
  return null
}

const create_glyph_cursor = (ctx) => {
  const { state, client } = ctx
  const r = ctx.req.r
  const id = r.u32()
  const source = r.u32()
  const mask = r.u32()
  const sourceChar = r.u16()
  const maskChar = r.u16()
  const fore = { red: r.u16(), green: r.u16(), blue: r.u16() }
  const back = { red: r.u16(), green: r.u16(), blue: r.u16() }
  if (ctx.res(source, 'font') === null) return ctx.error(ERROR.Font, source)
  if (ctx.res(mask, 'font') === null) return ctx.error(ERROR.Font, mask)
  if (!client_owns(client, id) || state.resources.has(id)) return ctx.error(ERROR.IDChoice, id)
  add_resource(state, client, id, { type: 'cursor', kind: 'glyph', source, mask, sourceChar, maskChar, fore, back })
  return null
}

const free_cursor = (ctx) => {
  const id = ctx.req.r.u32()
  const cursor = ctx.res(id, 'cursor')
  if (cursor === null) return ctx.error(ERROR.Cursor, id)
  if (ctx.state.cursor?.sourceId === id) cursor_hooks(ctx.state).set_cursor(ctx.state, 'default')
  ctx.state.cursorNames?.delete(id)
  free_resource(ctx.state, id)
  return null
}

const recolor_cursor = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const fore = { red: r.u16(), green: r.u16(), blue: r.u16() }
  const back = { red: r.u16(), green: r.u16(), blue: r.u16() }
  const cursor = ctx.res(id, 'cursor')
  if (cursor === null) return ctx.error(ERROR.Cursor, id)
  cursor.fore = fore
  cursor.back = back
  if (cursor.kind === 'pixmap' && ctx.state.resources.has(cursor.source)) snapshot_pixmaps(ctx.state, cursor)
  if (ctx.state.cursor?.sourceId === id) refresh_cursor(ctx.state, id)
  return null
}

export const CURSOR_HANDLERS = {
  [CORE.CreateCursor]: create_cursor,
  [CORE.CreateGlyphCursor]: create_glyph_cursor,
  [CORE.FreeCursor]: free_cursor,
  [CORE.RecolorCursor]: recolor_cursor,
}
