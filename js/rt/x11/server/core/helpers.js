// shared parsing and delivery helpers for the core request handlers.

import { CW, EVENT_MASK } from '../protocol/opcodes.js'
import { free_resource } from '../resources.js'
import { destroy_damage } from '../damage.js'

export const client_of = (state, record) =>
  state.clients.find((client) => client.id === record?.owner) ?? null

export const has_redirect = (state, window, client) => {
  const masks = window?.attributes?.eventMasks
  if (masks === undefined) return false
  for (const [owner, mask] of masks) {
    if (client !== undefined && owner === client.id) continue
    if ((mask & EVENT_MASK.SubstructureRedirect) !== 0) return true
  }
  return false
}

const flag = (slot) => (slot & 0xff) !== 0
const low8 = (slot) => slot & 0xff
const low16 = (slot) => slot & 0xffff
export const signed16 = (slot) => (slot << 16) >> 16

/**
 * Read a CW value list in exact bit order. Every entry occupies a CARD32 slot
 * on the wire, regardless of the attribute's actual width.
 */
export const read_cw_values = (r, mask) => {
  const values = {}
  if (mask & CW.BackPixmap) values.backgroundPixmap = r.u32()
  if (mask & CW.BackPixel) values.backgroundPixel = r.u32()
  if (mask & CW.BorderPixmap) values.borderPixmap = r.u32()
  if (mask & CW.BorderPixel) values.borderPixel = r.u32()
  if (mask & CW.BitGravity) values.bitGravity = low8(r.u32())
  if (mask & CW.WinGravity) values.winGravity = low8(r.u32())
  if (mask & CW.BackingStore) values.backingStore = low8(r.u32())
  if (mask & CW.BackingPlanes) values.backingPlanes = r.u32()
  if (mask & CW.BackingPixel) values.backingPixel = r.u32()
  if (mask & CW.OverrideRedirect) values.overrideRedirect = flag(r.u32())
  if (mask & CW.SaveUnder) values.saveUnder = flag(r.u32())
  if (mask & CW.EventMask) values.eventMask = r.u32()
  if (mask & CW.DontPropagate) values.dontPropagate = low16(r.u32())
  if (mask & CW.Colormap) values.colormap = r.u32()
  if (mask & CW.Cursor) values.cursor = r.u32()
  return values
}

export const read_string = (r, length) => {
  const value = r.string8(length)
  r.align()
  return value
}

export const free_window_damage = (state, id) => {
  for (const [key, record] of [...state.damage]) {
    if (record.drawable === id) destroy_damage(state, key)
  }
}

export const free_window_pixmap = (state, window) => {
  if (typeof window.pixmap === 'number') free_resource(state, window.pixmap)
  window.pixmap = null
}

const CONFIGURE = { X: 1, Y: 2, Width: 4, Height: 8, Border: 16, Sibling: 32, StackMode: 64 }

export const read_configure = (r, mask) => {
  const values = {}
  if (mask & CONFIGURE.X) values.x = signed16(r.u32())
  if (mask & CONFIGURE.Y) values.y = signed16(r.u32())
  if (mask & CONFIGURE.Width) values.width = r.u32() & 0xffff
  if (mask & CONFIGURE.Height) values.height = r.u32() & 0xffff
  if (mask & CONFIGURE.Border) values.borderWidth = r.u32() & 0xffff
  if (mask & CONFIGURE.Sibling) values.sibling = r.u32()
  if (mask & CONFIGURE.StackMode) values.stackMode = r.u32() & 0xff
  return values
}

export const configure_state = (state, window) => {
  const parent = state.resources.get(window.parent)
  return {
    x: window.x, y: window.y, width: window.width, height: window.height,
    borderWidth: window.borderWidth, order: parent?.children?.indexOf(window.id) ?? -1,
  }
}

export const same_configure = (before, after) =>
  before.x === after.x && before.y === after.y && before.width === after.width &&
  before.height === after.height && before.borderWidth === after.borderWidth &&
  before.order === after.order

export const is_descendant = (state, ancestorId, startId) => {
  let current = state.resources.get(startId)
  while (current !== undefined && current !== null) {
    if (current.id === ancestorId) return true
    if (current.parent === 0) return false
    current = state.resources.get(current.parent)
  }
  return false
}


