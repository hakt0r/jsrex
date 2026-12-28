// core/cursor — cursor resources sourced from pixmaps, pictures or font glyphs.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { add_resource, client_owns, free_resource } from '../resources.js'
import { is_core_master, masters_of, resolve_master } from '../input/masters.js'
import { create_animator } from './cursor-anim.js'

const BAD_ID_CHOICE = 14
const cursor_hooks = (state) => state.hooks.cursor

const pair_of = (state, master = null) => {
  if (!(state.input?.masters instanceof Map)) return null
  const resolved = resolve_master(state, master)
  return resolved === null || is_core_master(state, resolved) ? null : resolved
}

const target_meta = (state, master = null) => {
  const pair = pair_of(state, master)
  return pair === null ? state.cursor ?? null : pair.cursor.image ?? null
}

const set_target_meta = (state, meta, master = null) => {
  const pair = pair_of(state, master)
  if (pair === null) state.cursor = meta
  else pair.cursor.image = meta
  return meta
}

const target_resource_id = (state, master = null) => {
  const pair = pair_of(state, master)
  return pair === null ? state.pointerCursor : pair.cursor.resourceId
}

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

const fallback_default = (state, cursor, master = null) => {
  cursor_hooks(state).set_cursor(state, 'default', master)
  const current = target_meta(state, master) ?? {}
  set_target_meta(state, { ...current, id: cursor.id, sourceId: cursor.id }, master)
  return null
}

const cursor_key = (cursor) => `cursor:${cursor.id}:${cursor.version ?? 0}`

const snapshot_pixmaps = (state, cursor) => {
  const hooks = cursor_hooks(state)
  const source = state.resources.get(cursor.source) ?? null
  const mask = cursor.mask === 0 || cursor.mask === null || cursor.mask === undefined
    ? null
    : state.resources.get(cursor.mask) ?? null
  const start = hooks.cursor_from_pixmaps(state, source, mask, rgb(cursor.fore), rgb(cursor.back),
    cursor.x ?? 0, cursor.y ?? 0, cursor, null)
  return Promise.resolve(start).catch(the_error)
}

const install_snapshot = (state, cursor, master = null) => {
  const ready = cursor.snapshot ?? Promise.resolve(cursor.pixels)
  return Promise.resolve(ready).then((bytes) => {
    if (cursor.snapshot !== undefined && state.resources.get(cursor.id) !== cursor) return null
    const selected = target_resource_id(state, master)
    if (selected !== undefined && selected !== cursor.id) return null
    if (bytes instanceof Uint8Array) cursor.pixels = bytes
    if (!(cursor.pixels instanceof Uint8Array)) return fallback_default(state, cursor, master)
    const current = target_meta(state, master) ?? {}
    set_target_meta(state, { ...cursor, ...current, id: cursor.id, sourceId: cursor.id }, master)
    const x = cursor.hotspotX ?? cursor.x ?? 0
    const y = cursor.hotspotY ?? cursor.y ?? 0
    return cursor_hooks(state).cursor_from_pixmaps(state, cursor, null, null, null, x, y, null, master, cursor_key(cursor))
  }).catch(the_error)
}

const install_glyph = (state, cursor, master = null) => {
  cursor_hooks(state).set_cursor(state, GLYPH_SHAPES.get(cursor.sourceChar) ?? 'default', master)
  const current = target_meta(state, master) ?? {}
  set_target_meta(state, { ...current, id: cursor.id, sourceId: cursor.id }, master)
  return null
}

const install_picture = (state, cursor, master = null) => {
  if (has_snapshot(cursor)) return install_snapshot(state, cursor, master)
  const source = state.resources.get(cursor.source) ?? null
  if (source === null || !(source.drawable > 0)) return fallback_default(state, cursor, master)
  set_target_meta(state, { ...cursor, id: cursor.id, sourceId: cursor.id }, master)
  return Promise.resolve(cursor_hooks(state).cursor_from_pixmaps(state, source, null, null, null,
    cursor.x ?? 0, cursor.y ?? 0, null, master, cursor_key(cursor))).catch(the_error)
}

const install_pixmaps = (state, cursor, master = null) => {
  if (has_snapshot(cursor)) return install_snapshot(state, cursor, master)
  const source = state.resources.get(cursor.source) ?? null
  const mask = cursor.mask === 0 || cursor.mask === null || cursor.mask === undefined
    ? null
    : state.resources.get(cursor.mask) ?? null
  set_target_meta(state, { ...cursor, width: source?.width ?? 24, height: source?.height ?? 24 }, master)
  return Promise.resolve(cursor_hooks(state).cursor_from_pixmaps(state, source, mask,
    rgb(cursor.fore), rgb(cursor.back), cursor.x ?? 0, cursor.y ?? 0, null, master, cursor_key(cursor))).catch(the_error)
}

const animator = create_animator({
  pair_of, cursor_key, cursor_hooks, set_target_meta, snapshot_pixmaps, install_glyph, fallback_default,
})

export const cancel_cursor_animations = animator.cancel

export const create_anim_cursor_resource = (ctx, id, frames) => {
  const { state, client } = ctx
  if (frames.length === 0) return ctx.error(ERROR.Value, 0)
  const records = []
  for (const frame of frames) {
    const record = ctx.res(frame.cursor, 'cursor')
    if (record === null) return ctx.error(ERROR.Cursor, frame.cursor)
    records.push(record)
  }
  if (state.resources.has(id)) return ctx.error(BAD_ID_CHOICE, id)
  const cursor = animator.attach(state, {
    ...records[0], type: 'cursor', kind: 'anim', id, owner: client.id,
    frames: animator.prepare(state, records, frames),
  })
  state.resources.set(id, cursor)
  return null
}

export const apply_cursor = (state, cursor, force = false, master = null) => {
  if (cursor === null || cursor === undefined || cursor.type !== 'cursor') return null
  if (cursor.kind === 'anim') return animator.apply_anim_cursor(state, cursor, force, master)
  animator.stop_animation(state, master)
  if (!force && target_meta(state, master)?.sourceId === cursor.id) return null
  if (cursor.kind === 'glyph') return install_glyph(state, cursor, master)
  if (cursor.kind === 'picture') return install_picture(state, cursor, master)
  if (cursor.kind === 'pixmap') return install_pixmaps(state, cursor, master)
  return null
}

export const refresh_cursor = (state, id, master = null) => {
  const cursor = state.resources.get(id) ?? null
  if (cursor === null || cursor.type !== 'cursor') return null
  if (master === null && state.pointerCursor !== undefined && state.pointerCursor !== id) return null
  return apply_cursor(state, cursor, true, master)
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

const selected_by = (state, id) => {
  const masters = masters_of(state)
  if (!(masters instanceof Map) || masters.size === 0) {
    return state.cursor?.sourceId === id ? [null] : []
  }
  const core_id = state.input?.core?.pointer ?? 2
  const result = []
  for (const pair of masters.values()) {
    if (pair.pointerId === core_id) {
      if (state.cursor?.sourceId === id || pair.cursor.image?.sourceId === id || pair.cursor.resourceId === id) result.push(pair)
    } else if (pair.cursor.image?.sourceId === id || pair.cursor.resourceId === id) result.push(pair)
  }
  return result
}

const free_cursor = (ctx) => {
  const id = ctx.req.r.u32()
  const cursor = ctx.res(id, 'cursor')
  if (cursor === null) return ctx.error(ERROR.Cursor, id)
  cancel_cursor_animations(ctx.state, id)
  for (const master of selected_by(ctx.state, id)) {
    cursor_hooks(ctx.state).set_cursor(ctx.state, 'default', master)
    const meta = target_meta(ctx.state, master)
    if (meta !== null && meta !== undefined) {
      const current = master === null || is_core_master(ctx.state, master) ? ctx.state.cursor ?? {} : master.cursor.image ?? {}
      set_target_meta(ctx.state, { ...current, sourceId: undefined, id: undefined }, master)
    }
  }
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
  cursor.version = (cursor.version ?? 0) + 1
  if (cursor.kind === 'pixmap' && ctx.state.resources.has(cursor.source)) snapshot_pixmaps(ctx.state, cursor)
  for (const master of selected_by(ctx.state, id)) refresh_cursor(ctx.state, id, master)
  return null
}

export const CURSOR_HANDLERS = {
  [CORE.CreateCursor]: create_cursor,
  [CORE.CreateGlyphCursor]: create_glyph_cursor,
  [CORE.FreeCursor]: free_cursor,
  [CORE.RecolorCursor]: recolor_cursor,
}
