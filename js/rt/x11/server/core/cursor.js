// core/cursor — cursor resources sourced from pixmaps, pictures or font glyphs.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { add_resource, client_owns, free_resource } from '../resources.js'

const cursor_hooks = (state) => state.hooks.cursor

const the_error = (error) => error

const GLYPH_SHAPES = new Map([
  [34, 'crosshair'],
  [52, 'crosshair'],
  [68, 'default'],
  [130, 'default'],
  [152, 'text'],
  [153, 'text'],
  [150, 'wait'],
])

const right = (value) => Math.round((value / 65535) * 255)
const rgb = (color) => ({ r: right(color.red), g: right(color.green), b: right(color.blue), a: 255 })

const install_pixmaps = (state, cursor) => {
  const source = state.resources.get(cursor.source) ?? null
  const mask = cursor.mask === 0 ? null : state.resources.get(cursor.mask) ?? null
  state.cursor = { ...cursor, width: source?.width ?? 24, height: source?.height ?? 24 }
  return cursor_hooks(state).cursor_from_pixmaps(state, source, mask, rgb(cursor.fore), rgb(cursor.back), cursor.x ?? 0, cursor.y ?? 0)
    .catch(the_error)
}

const install_glyph = (state, cursor) => {
  cursor_hooks(state).set_cursor(state, GLYPH_SHAPES.get(cursor.sourceChar) ?? 'default')
  state.cursor = { ...state.cursor, id: cursor.id, sourceId: cursor.id }
  return null
}

const install_picture = (state, cursor) => {
  const source = state.resources.get(cursor.source) ?? null
  if (source === null || !(source.drawable > 0)) {
    cursor_hooks(state).set_cursor(state, 'default')
    state.cursor = { ...state.cursor, id: cursor.id, sourceId: cursor.id }
    return null
  }
  state.cursor = { ...cursor, id: cursor.id, sourceId: cursor.id }
  return cursor_hooks(state).cursor_from_pixmaps(state, source, null, null, null,
    cursor.x ?? 0, cursor.y ?? 0).catch(the_error)
}

export const apply_cursor = (state, cursor) => {
  if (cursor === null || cursor === undefined || cursor.type !== 'cursor') return null
  if (state.cursor?.sourceId === cursor.id) return null
  if (cursor.kind === 'glyph') return install_glyph(state, cursor)
  if (cursor.kind === 'picture') return install_picture(state, cursor)
  if (cursor.kind === 'pixmap') return install_pixmaps(state, cursor)
  return null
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
  add_resource(state, client, id, { type: 'cursor', kind: 'pixmap', source, mask, x, y, fore, back })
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
  if (ctx.state.cursor?.sourceId === id) install_pixmaps(ctx.state, cursor)
  return null
}

export const CURSOR_HANDLERS = {
  [CORE.CreateCursor]: create_cursor,
  [CORE.CreateGlyphCursor]: create_glyph_cursor,
  [CORE.FreeCursor]: free_cursor,
  [CORE.RecolorCursor]: recolor_cursor,
}
