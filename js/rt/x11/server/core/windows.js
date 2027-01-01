// core/windows — the window tree, attributes, mapping and geometry requests.

import { CORE, ERROR, EVENT_MASK, STACK_MODE, VISIBILITY } from '../protocol/opcodes.js'
import { depth_of_visual } from '../state.js'
import { circulate_request_event, configure_request_event, visibility_event } from '../protocol/events.js'
import { client_owns, free_resource } from '../resources.js'
import * as windows from '../windows.js'
import {
  client_mask,
  deliver_masked,
  notify_circulate,
  notify_configure,
  notify_create,
  notify_destroy,
  notify_map,
  notify_reparent,
  notify_unmap,
  request_map,
} from '../events.js'
import {
  configure_state,
  free_window_damage,
  free_window_pixmap,
  has_redirect,
  is_descendant,
  read_configure,
  read_cw_values,
  same_configure,
} from './helpers.js'
import { clear_owner_of } from '../selections.js'
import { release_focus } from './input.js'
import { capture_pointer_focus, sync_pointer_focus } from './pointer-focus.js'

const drawables = (state) => state.hooks.drawables
const input = (state) => state.hooks.input
const present = (state) => state.hooks.present
const scene_changed = (state) => drawables(state)?.scene_changed?.(state)
const notify_visibility = (state, window) =>
  deliver_masked(state, window, EVENT_MASK.VisibilityChange, (client, seq) =>
    visibility_event(seq, { window: window.id, state: VISIBILITY.Unobscured }, client.little))
const window_box = (state, window) => {
  const origin = windows.absolute_position(state, window)
  const border = window.borderWidth ?? 0
  return {
    x: origin.x - border, y: origin.y - border,
    width: window.width + border * 2, height: window.height + border * 2,
  }
}
const full_box = (window) => ({ x: 0, y: 0, width: window.width, height: window.height })
const notify_exposed = (state, window, box = null) => {
  const hook = drawables(state)?.notify_exposed
  return typeof hook === 'function' ? hook(state, window, box) : 0
}
const expose_area = (state, box, skip = null) => {
  const hook = drawables(state)?.expose_area
  if (typeof hook === 'function') hook(state, box, skip)
  return null
}

const background_defined = (values) =>
  values.backgroundPixel !== undefined || (values.backgroundPixmap !== undefined && values.backgroundPixmap > 1)

const expose_mapped_descendants = (state, window) => {
  for (const child of window.children) {
    const record = state.resources.get(child)
    if (record === undefined || record === null || record.mapped !== true) continue
    drawables(state).notify_mapped(state, record)
    expose_mapped_descendants(state, record)
  }
}

const create_window = (ctx) => {
  const { state, client, req } = ctx
  const r = req.r
  const wid = r.u32()
  const parentId = r.u32()
  const x = r.i16()
  const y = r.i16()
  const width = r.u16()
  const height = r.u16()
  const borderWidth = r.u16()
  const windowClass = r.u16()
  const visual = r.u32()
  const mask = r.u32()
  const parent = ctx.res(parentId, 'window')
  if (parent === null) return ctx.error(ERROR.Window, parentId)
  if (!client_owns(client, wid)) return ctx.error(ERROR.IDChoice, wid)
  if (state.resources.has(wid)) return ctx.error(ERROR.IDChoice, wid)
  const values = read_cw_values(r, mask)
  const eventMask = values.eventMask ?? 0
  delete values.eventMask
  if (values.backgroundPixmap !== undefined || values.backgroundPixel !== undefined) values.backgroundNone = !background_defined(values)
  const windowVisual = visual === 0 ? parent.visual : visual
  const depth = depth_of_visual(state, windowVisual)
  if (depth === null) return ctx.error(ERROR.Match, wid)
  if (values.colormap === undefined || values.colormap === 0) {
    values.colormap = parent.attributes?.colormap ?? state.screen.defaultColormap
  }
  const window = windows.create_window(state, client, parent, wid, {
    x, y, width, height, borderWidth,
    depth,
    windowClass: windowClass === 0 ? parent.class : windowClass,
    visual: windowVisual,
    attributes: values,
  })
  if (eventMask !== 0) windows.set_event_mask(window, client, eventMask)
  drawables(state).window_background(state, window)
  notify_create(state, parent, window)
  scene_changed(state)
  if (values.cursor !== undefined) input(state).sync_pointer_cursor(state)
  return null
}

const change_window_attributes = (ctx) => {
  const r = ctx.req.r
  const windowId = r.u32()
  const mask = r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const values = read_cw_values(r, mask)
  if (values.colormap !== undefined && values.colormap !== 0 && ctx.res(values.colormap, 'colormap') === null)
    return ctx.error(ERROR.Colormap, values.colormap)
  if (values.cursor !== undefined && values.cursor !== 0 && ctx.res(values.cursor, 'cursor') === null)
    return ctx.error(ERROR.Cursor, values.cursor)
  if (values.backgroundPixmap !== undefined && values.backgroundPixmap > 1 && ctx.res(values.backgroundPixmap, 'pixmap') === null)
    return ctx.error(ERROR.Pixmap, values.backgroundPixmap)
  if (values.borderPixmap !== undefined && values.borderPixmap > 1 && ctx.res(values.borderPixmap, 'pixmap') === null)
    return ctx.error(ERROR.Pixmap, values.borderPixmap)
  if (values.eventMask !== undefined) {
    windows.set_event_mask(window, ctx.client, values.eventMask)
    delete values.eventMask
  }
  if (values.backgroundPixmap !== undefined || values.backgroundPixel !== undefined) values.backgroundNone = !background_defined(values)
  const previousPixel = window.attributes.backgroundPixel
  const previousPixmap = window.attributes.backgroundPixmap
  const previousNone = window.attributes.backgroundNone
  Object.assign(window.attributes, values)
  const backgroundChanged = previousNone !== window.attributes.backgroundNone ||
    previousPixel !== window.attributes.backgroundPixel ||
    previousPixmap !== window.attributes.backgroundPixmap
  if ((values.backgroundPixmap !== undefined || values.backgroundPixel !== undefined) && backgroundChanged) {
    drawables(ctx.state).window_background(ctx.state, window)
  }
  if (values.cursor !== undefined) input(ctx.state).sync_pointer_cursor(ctx.state)
  return null
}

const get_window_attributes = (ctx) => {
  const windowId = ctx.req.r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  const a = window.attributes
  let all = 0
  for (const mask of a.eventMasks.values()) all |= mask
  const your = client_mask(window, ctx.client)
  return ctx.reply(a.backingStore, (w) => {
    w.u32(window.visual)
    w.u16(window.class)
    w.u8(a.bitGravity).u8(a.winGravity)
    w.u32(a.backingPlanes).u32(a.backingPixel)
    w.u8(a.saveUnder ? 1 : 0)
    w.u8(windows.is_viewable(ctx.state, window) ? 1 : 0)
    w.u8(windows.map_state(ctx.state, window)).u8(a.overrideRedirect ? 1 : 0)
    w.u32(a.colormap).u32(all >>> 0).u32(your >>> 0)
    w.u16(a.dontPropagate).pad(2)
  })
}

const free_window = (state, window, emit = true) => {
  if (emit) capture_pointer_focus(state)
  const box = emit ? window_box(state, window) : null
  const was_viewable = emit && windows.is_viewable(state, window)
  if (emit && window.mapped === true) notify_unmap(state, window)
  release_focus(state, window, { force: true })
  clear_owner_of(state, window.id)
  for (const child of [...window.children]) {
    const record = state.resources.get(child)
    if (record !== undefined) free_window(state, record, false)
  }
  notify_destroy(state, window)
  free_window_damage(state, window.id)
  free_window_pixmap(state, window)
  drawables(state).drawable_destroy(state, window)
  const parent = state.resources.get(window.parent)
  if (parent !== undefined && parent !== null) parent.children = parent.children.filter((id) => id !== window.id)
  window.mapped = false
  if (emit) sync_pointer_focus(state)
  free_resource(state, window.id)
  if (was_viewable) expose_area(state, box)
  scene_changed(state)
}

const destroy_window = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  if (id === state.screen.root) return ctx.error(ERROR.Value, id)
  free_window(state, window)
  return null
}

const destroy_subwindows = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  for (const child of [...window.children]) {
    const record = state.resources.get(child)
    if (record !== undefined) free_window(state, record)
  }
  return null
}

const reparent_window = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const id = r.u32()
  const parentId = r.u32()
  const x = r.i16()
  const y = r.i16()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const parent = ctx.res(parentId, 'window')
  if (parent === null) return ctx.error(ERROR.Window, parentId)
  if (is_descendant(state, id, parentId)) return ctx.error(ERROR.Match, id)
  const oldParent = state.resources.get(window.parent) ?? null
  const was_viewable = windows.is_viewable(state, window)
  const oldBox = window_box(state, window)
  windows.reparent(state, window, parent, x, y)
  drawables(state).window_background(state, window)
  notify_reparent(state, window, oldParent)
  if (was_viewable) expose_area(state, oldBox, window.id)
  if (windows.is_viewable(state, window)) notify_exposed(state, window, full_box(window))
  scene_changed(state)
  sync_pointer_focus(state)
  return null
}

const map_window = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const parent = state.resources.get(window.parent)
  if (!window.attributes.overrideRedirect && has_redirect(state, parent, ctx.client)) {
    request_map(state, window)
    return null
  }
  windows.map_one(state, window)
  notify_map(state, window)
  drawables(state).window_background(state, window)
  drawables(state).notify_mapped(state, window)
  if (windows.is_viewable(state, window)) {
    expose_mapped_descendants(state, window)
    notify_visibility(state, window)
  }
  scene_changed(state)
  sync_pointer_focus(state)
  return null
}

const map_subwindows = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const parent = ctx.res(id, 'window')
  if (parent === null) return ctx.error(ERROR.Window, id)
  for (const child of [...parent.children]) {
    const window = state.resources.get(child)
    if (window === undefined || window.mapped) continue
    windows.map_one(state, window)
    notify_map(state, window)
    drawables(state).window_background(state, window)
    drawables(state).notify_mapped(state, window)
    if (windows.is_viewable(state, window)) {
      expose_mapped_descendants(state, window)
      notify_visibility(state, window)
    }
  }
  scene_changed(state)
  sync_pointer_focus(state)
  return null
}

const unmap_window = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const was_viewable = windows.is_viewable(state, window)
  const box = window_box(state, window)
  windows.unmap_one(state, window)
  notify_unmap(state, window)
  release_focus(state, window)
  if (was_viewable) expose_area(state, box)
  scene_changed(state)
  sync_pointer_focus(state)
  return null
}

const unmap_subwindows = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const parent = ctx.res(id, 'window')
  if (parent === null) return ctx.error(ERROR.Window, id)
  const exposed = []
  for (const child of [...parent.children]) {
    const window = state.resources.get(child)
    if (window === undefined || !window.mapped) continue
    if (windows.is_viewable(state, window)) exposed.push(window_box(state, window))
    windows.unmap_one(state, window)
    notify_unmap(state, window)
  }
  for (const box of exposed) expose_area(state, box)
  release_focus(state, parent)
  scene_changed(state)
  sync_pointer_focus(state)
  return null
}

const configure_window = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const id = r.u32()
  const mask = r.u16()
  r.pad(2)
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const values = read_configure(r, mask)
  const parent = state.resources.get(window.parent)
  if (!window.attributes.overrideRedirect && has_redirect(state, parent, ctx.client)) {
    deliver_masked(state, parent, EVENT_MASK.SubstructureRedirect, (client, seq) =>
      configure_request_event(seq, {
        parent: parent.id,
        window: window.id,
        sibling: values.sibling ?? 0,
        x: values.x ?? window.x,
        y: values.y ?? window.y,
        width: values.width ?? window.width,
        height: values.height ?? window.height,
        border: values.borderWidth ?? window.borderWidth,
        valueMask: mask,
      }, client.little))
    return null
  }
  const before = configure_state(state, window)
  const oldBox = window_box(state, window)
  const was_viewable = windows.is_viewable(state, window)
  if (values.x !== undefined) window.x = values.x
  if (values.y !== undefined) window.y = values.y
  if (values.width !== undefined) window.width = values.width
  if (values.height !== undefined) window.height = values.height
  if (values.borderWidth !== undefined) window.borderWidth = values.borderWidth
  if (values.stackMode !== undefined) windows.restack(state, window, values.sibling ?? 0, values.stackMode)
  else if (values.sibling !== undefined) windows.restack(state, window, values.sibling, STACK_MODE.Above)
  const after = configure_state(state, window)
  if (same_configure(before, after)) return null
  const newBox = window_box(state, window)
  const resized = before.width !== after.width || before.height !== after.height
  const restacked = before.order !== after.order
  const moved = oldBox.x !== newBox.x || oldBox.y !== newBox.y ||
    oldBox.width !== newBox.width || oldBox.height !== newBox.height
  if (resized && window.mapped === true) drawables(state).window_background(state, window, true)
  notify_configure(state, window)
  present(state).notify_configure(state, window)
  if (was_viewable && resized) notify_exposed(state, window, full_box(window))
  if (was_viewable && restacked) notify_exposed(state, window, full_box(window))
  if (was_viewable && (moved || resized || restacked)) {
    expose_area(state, restacked && !moved && !resized ? newBox : oldBox, window.id)
  }
  scene_changed(state)
  sync_pointer_focus(state)
  return null
}

const circulate_window = (ctx) => {
  const { state, req } = ctx
  const direction = req.data
  const id = req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const parent = state.resources.get(window.parent)
  if (!window.attributes.overrideRedirect && has_redirect(state, parent, ctx.client)) {
    deliver_masked(state, parent, EVENT_MASK.SubstructureRedirect, (client, seq) =>
      circulate_request_event(seq, { parent: parent.id, window: window.id, place: direction }, client.little))
    return null
  }
  const was_viewable = windows.is_viewable(state, window)
  const box = window_box(state, window)
  const oldIndex = state.resources.get(window.parent)?.children?.indexOf(window.id) ?? -1
  if (direction === 0) windows.raise_window(state, window)
  else windows.lower_window(state, window)
  const changed = (state.resources.get(window.parent)?.children?.indexOf(window.id) ?? -1) !== oldIndex
  notify_circulate(state, window, direction)
  if (was_viewable && changed) {
    notify_exposed(state, window, full_box(window))
    expose_area(state, box, window.id)
  }
  scene_changed(state)
  sync_pointer_focus(state)
  return null
}

const get_geometry = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const drawable = ctx.res(id, 'drawable')
  if (drawable === null) return ctx.error(ERROR.Drawable, id)
  const isWindow = drawable.type === 'window'
  const root = isWindow ? windows.root_of(state, drawable) : null
  return ctx.reply(drawable.depth, (w) => {
    w.u32(root?.id ?? 0)
    w.i16(isWindow ? drawable.x : 0)
    w.i16(isWindow ? drawable.y : 0)
    w.u16(drawable.width).u16(drawable.height)
    w.u16(isWindow ? drawable.borderWidth : 0)
    w.pad(2)
  })
}

const query_tree = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const root = windows.root_of(state, window)
  const children = [...window.children]
  return ctx.reply(0, (w) => {
    w.u32(root?.id ?? 0)
    w.u32(window.parent)
    w.u16(children.length).pad(14)
    for (const child of children) w.u32(child)
  })
}

export const WINDOW_HANDLERS = {
  [CORE.CreateWindow]: create_window,
  [CORE.ChangeWindowAttributes]: change_window_attributes,
  [CORE.GetWindowAttributes]: get_window_attributes,
  [CORE.DestroyWindow]: destroy_window,
  [CORE.DestroySubwindows]: destroy_subwindows,
  [CORE.ReparentWindow]: reparent_window,
  [CORE.MapWindow]: map_window,
  [CORE.MapSubwindows]: map_subwindows,
  [CORE.UnmapWindow]: unmap_window,
  [CORE.UnmapSubwindows]: unmap_subwindows,
  [CORE.ConfigureWindow]: configure_window,
  [CORE.CirculateWindow]: circulate_window,
  [CORE.GetGeometry]: get_geometry,
  [CORE.QueryTree]: query_tree,
}

