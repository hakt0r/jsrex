import { ERROR, EVENT_MASK, VISIBILITY } from '../protocol/opcodes.js'
import { visibility_event } from '../protocol/events.js'
import * as windows from '../windows.js'
import { deliver_masked, notify_map, notify_unmap, request_map } from '../events.js'
import { has_redirect } from './helpers.js'
import { release_focus } from './input.js'
import { sync_pointer_focus } from './pointer-focus.js'

const drawables = (state) => state.hooks.drawables
export const scene_changed = (state) => drawables(state)?.scene_changed?.(state)
const notify_visibility = (state, window) =>
  deliver_masked(state, window, EVENT_MASK.VisibilityChange, (client, seq) =>
    visibility_event(seq, { window: window.id, state: VISIBILITY.Unobscured }, client.little))
export const window_box = (state, window) => {
  const origin = windows.absolute_position(state, window)
  const border = window.borderWidth ?? 0
  return {
    x: origin.x - border, y: origin.y - border,
    width: window.width + border * 2, height: window.height + border * 2,
  }
}
export const full_box = (window) => ({ x: 0, y: 0, width: window.width, height: window.height })
export const notify_exposed = (state, window, box = null) => {
  const hook = drawables(state)?.notify_exposed
  return typeof hook === 'function' ? hook(state, window, box) : 0
}
export const expose_area = (state, box, skip = null) => {
  const hook = drawables(state)?.expose_area
  if (typeof hook === 'function') hook(state, box, skip)
  return null
}

const expose_mapped_descendants = (state, window) => {
  for (const child of window.children) {
    const record = state.resources.get(child)
    if (record === undefined || record === null || record.mapped !== true) continue
    drawables(state).notify_mapped(state, record)
    expose_mapped_descendants(state, record)
  }
}

export const map_window = (ctx) => {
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

export const map_subwindows = (ctx) => {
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

export const unmap_window = (ctx) => {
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

export const unmap_subwindows = (ctx) => {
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
