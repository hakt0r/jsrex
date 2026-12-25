// windows — the window tree, attributes and stacking. No socket access.

import { MAP_STATE, STACK_MODE } from './protocol/opcodes.js'
import { add_resource, get_typed, next_id } from './resources.js'
import { input_contains } from './shapes.js'

export const default_attributes = (parent) => ({
  backgroundPixmap: 0,
  backgroundPixel: parent?.backgroundPixel ?? 0x000000,
  backgroundNone: true,
  borderPixmap: 0,
  borderPixel: 0,
  bitGravity: 0,
  winGravity: 0,
  backingStore: 0,
  backingPlanes: 0xffffffff,
  backingPixel: 0,
  overrideRedirect: false,
  saveUnder: false,
  eventMasks: new Map(),
  dontPropagate: 0,
  colormap: parent?.colormap ?? 0,
  cursor: 0,
})

export const create_window = (state, client, parent, id, { x, y, width, height, borderWidth, depth, windowClass, visual, attributes }) => {
  const record = {
    type: 'window',
    id,
    parent: parent.id,
    children: [],
    x,
    y,
    width,
    height,
    borderWidth,
    depth: depth === 0 ? parent.depth : depth,
    class: windowClass,
    visual,
    mapped: false,
    attributes: { ...default_attributes(parent), ...attributes },
    pixmap: null,
    redirect: null,
    created: true,
  }
  add_resource(state, client, id, record)
  parent.children.push(id)
  return state.resources.get(id)
}

export const window_of = (state, id) => get_typed(state, id, 'window')

export const root_window = (state) => state.resources.get(state.screen.root)

export const is_viewable = (state, window) => {
  let current = window
  while (current !== null && current !== undefined) {
    if (!current.mapped) return false
    if (current.parent === 0) break
    current = state.resources.get(current.parent)
  }
  return true
}

export const map_state = (state, window) => {
  if (!window.mapped) return MAP_STATE.Unmapped
  return is_viewable(state, window) ? MAP_STATE.Viewable : MAP_STATE.Unviewable
}

export const absolute_position = (state, window) => {
  let x = 0
  let y = 0
  let current = window
  while (current !== null && current !== undefined && current.parent !== 0) {
    x += current.x + current.borderWidth
    y += current.y + current.borderWidth
    current = state.resources.get(current.parent)
  }
  return { x, y }
}

export const child_at = (state, window, x, y) => {
  for (let index = window.children.length - 1; index >= 0; index--) {
    const child = state.resources.get(window.children[index])
    // InputOnly windows still take part in pointer picking; they only cannot be
    // drawn. A menu's click catcher is exactly such a window.
    if (child === undefined || !child.mapped) continue
    const border = child.borderWidth ?? 0
    const left = child.x + border
    const top = child.y + border
    if (x < left || y < top || x >= left + child.width || y >= top + child.height) continue
    if (!input_contains(child, x - left, y - top)) continue
    return child.id
  }
  return 0
}

export const scene_signature = (state) => {
  const root = root_window(state)
  if (root === null || root === undefined) return ''
  const parts = []
  const visit = (window) => {
    if (window === undefined || window === null) return
    const origin = absolute_position(state, window)
    parts.push(`${window.id}:${window.mapped === true ? 1 : 0}:${origin.x},${origin.y},${window.width},${window.height},${window.borderWidth}`)
    for (const child of window.children) visit(state.resources.get(child))
  }
  for (const child of root.children) {
    const window = state.resources.get(child)
    if (window !== undefined) visit(window)
  }
  return parts.join('|')
}

export const root_of = (state, window) => {
  let current = window
  while (current !== null && current !== undefined && current.parent !== 0) current = state.resources.get(current.parent)
  return current
}

export const map_one = (state, window, emit) => {
  if (window.mapped) return
  window.mapped = true
  emit?.('map', window)
}

export const unmap_one = (state, window, emit) => {
  if (!window.mapped) return
  window.mapped = false
  emit?.('unmap', window)
}

export const map_subtree = (state, window, emit) => {
  const visit = (current) => {
    map_one(state, current, emit)
    for (const child of current.children) visit(state.resources.get(child))
  }
  visit(window)
}

export const unmap_subtree = (state, window, emit) => {
  const visit = (current) => {
    unmap_one(state, current, emit)
    for (const child of current.children) visit(state.resources.get(child))
  }
  visit(window)
}

export const raise_window = (state, window) => {
  const parent = state.resources.get(window.parent)
  if (parent === undefined || parent === null) return
  const index = parent.children.indexOf(window.id)
  if (index < 0) return
  parent.children.splice(index, 1)
  parent.children.push(window.id)
}

export const lower_window = (state, window) => {
  const parent = state.resources.get(window.parent)
  if (parent === undefined || parent === null) return
  const index = parent.children.indexOf(window.id)
  if (index < 0) return
  parent.children.splice(index, 1)
  parent.children.unshift(window.id)
}

export const restack = (state, window, sibling, mode) => {
  const parent = state.resources.get(window.parent)
  if (parent === undefined || parent === null) return
  const from = parent.children.indexOf(window.id)
  if (from < 0) return
  parent.children.splice(from, 1)
  const at = sibling === 0 ? parent.children.length : parent.children.indexOf(sibling)
  const index = at < 0 ? parent.children.length : at
  if (mode === STACK_MODE.Above) parent.children.splice(index + 1, 0, window.id)
  else if (mode === STACK_MODE.Below) parent.children.splice(index, 0, window.id)
  else if (mode === STACK_MODE.TopIf) parent.children.push(window.id)
  else if (mode === STACK_MODE.BottomIf) parent.children.unshift(window.id)
  else parent.children.splice(index, 0, window.id)
}

export const reparent = (state, window, newParent, x, y) => {
  const oldParent = state.resources.get(window.parent)
  if (oldParent !== undefined && oldParent !== null) {
    oldParent.children = oldParent.children.filter((id) => id !== window.id)
  }
  window.parent = newParent.id
  window.x = x
  window.y = y
  newParent.children.push(window.id)
}

export const destroy_subtree = (state, window, destroy_window) => {
  for (const child of [...window.children]) {
    const record = state.resources.get(child)
    if (record !== undefined) destroy_window(state, record, true)
  }
  const parent = state.resources.get(window.parent)
  if (parent !== undefined && parent !== null) {
    parent.children = parent.children.filter((id) => id !== window.id)
  }
  state.resources.delete(window.id)
}

/** Apply a CW mask from `reader` to a window. */
export const apply_attributes = (state, window, mask, r) => {
  const a = window.attributes
  if (mask & 1) a.backgroundPixmap = r.u32()
  if (mask & 2) a.backgroundPixel = r.u32()
  if (mask & 4) a.borderPixmap = r.u32()
  if (mask & 8) a.borderPixel = r.u32()
  if (mask & 16) a.bitGravity = r.u8()
  if (mask & 32) a.winGravity = r.u8()
  if (mask & 64) a.backingStore = r.u8()
  if (mask & 128) a.backingPlanes = r.u32()
  if (mask & 256) a.backingPixel = r.u32()
  if (mask & 512) a.overrideRedirect = r.u8() !== 0
  if (mask & 1024) a.saveUnder = r.u8() !== 0
  if (mask & 2048) r.u32()
  if (mask & 4096) a.dontPropagate = r.u32()
  if (mask & 8192) a.colormap = r.u32()
  if (mask & 16384) a.cursor = r.u32()
  return window
}

export const set_event_mask = (window, client, mask) => {
  if (mask === 0) window.attributes.eventMasks.delete(client.id)
  else window.attributes.eventMasks.set(client.id, mask)
}

export const allocate_window_id = (state, client) => next_id(client)
