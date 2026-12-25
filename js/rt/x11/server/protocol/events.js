// events — exact 32-byte core event packets.

import { EVENT, NOTIFY_DETAIL, NOTIFY_MODE } from './opcodes.js'
import { writer } from './writer.js'

const event = (code, detail, sequence, little) => writer({ little, size: 32 }).u8(code).u8(detail).u16(sequence)

const finish = (w) => {
  while (w.length < 32) w.pad(1)
  return w.finish()
}

export const key_event = (type, sequence, { keycode, time, root, event: target, child, rootX, rootY, eventX, eventY, state, sameScreen = true }, little = true) => {
  const w = event(type, keycode, sequence, little)
  w.u32(time).u32(root).u32(target).u32(child)
  w.i16(rootX).i16(rootY).i16(eventX).i16(eventY)
  w.u16(state).u8(sameScreen ? 1 : 0).pad(1)
  return finish(w)
}

export const button_event = (type, sequence, fields, little = true) => key_event(type, sequence, fields, little)

export const motion_event = (sequence, { time, root, event: target, child, rootX, rootY, eventX, eventY, state, sameScreen = true }, little = true) => {
  const w = event(EVENT.MotionNotify, 0, sequence, little)
  w.u32(time).u32(root).u32(target).u32(child)
  w.i16(rootX).i16(rootY).i16(eventX).i16(eventY)
  w.u16(state).u8(sameScreen ? 1 : 0).pad(1)
  return finish(w)
}

export const enter_leave_event = (type, sequence, fields, little = true) => {
  const { detail = NOTIFY_DETAIL.Ancestor, time, root, event: target, child, rootX, rootY, eventX, eventY, state, mode = NOTIFY_MODE.Normal, sameScreen = true, focus = false } = fields
  const w = event(type, detail, sequence, little)
  w.u32(time).u32(root).u32(target).u32(child)
  w.i16(rootX).i16(rootY).i16(eventX).i16(eventY)
  w.u16(state).u8(mode).u8((sameScreen ? 1 : 0) | (focus ? 2 : 0))
  return finish(w)
}

export const focus_event = (type, sequence, { detail, event: target, mode }, little = true) => {
  const w = event(type, detail, sequence, little)
  w.u32(target).u8(mode).pad(3)
  return finish(w)
}

// KeymapNotify carries the 31-key vector straight after the code byte: it has
// no sequence number, unlike every other core event.
export const keymap_event = (keys, little = true) => {
  const w = writer({ little, size: 32 })
  w.u8(EVENT.KeymapNotify)
  for (let i = 0; i < 31; i++) w.u8(keys[i] ?? 0)
  return finish(w)
}

export const expose_event = (sequence, { window, x, y, width, height, count }, little = true) => {
  const w = event(EVENT.Expose, 0, sequence, little)
  w.u32(window).u16(x).u16(y).u16(width).u16(height).u16(count).pad(14)
  return finish(w)
}

export const graphics_expose_event = (sequence, { drawable, x, y, width, height, minor, count, major }, little = true) => {
  const w = event(EVENT.GraphicsExpose, 0, sequence, little)
  w.u32(drawable).u16(x).u16(y).u16(width).u16(height).u16(minor).u16(count).u8(major).pad(11)
  return finish(w)
}

export const no_expose_event = (sequence, { drawable, minor, major }, little = true) => {
  const w = event(EVENT.NoExpose, 0, sequence, little)
  w.u32(drawable).u16(minor).u8(major).pad(21)
  return finish(w)
}

export const visibility_event = (sequence, { window, state }, little = true) => {
  const w = event(EVENT.VisibilityNotify, 0, sequence, little)
  w.u32(window).u8(state).pad(23)
  return finish(w)
}

export const create_notify_event = (sequence, { parent, window, x, y, width, height, border, overrideRedirect }, little = true) => {
  const w = event(EVENT.CreateNotify, 0, sequence, little)
  w.u32(parent).u32(window).i16(x).i16(y).u16(width).u16(height).u16(border)
  w.u8(overrideRedirect ? 1 : 0).pad(9)
  return finish(w)
}

export const destroy_notify_event = (sequence, { event: source, window }, little = true) => {
  const w = event(EVENT.DestroyNotify, 0, sequence, little)
  w.u32(source).u32(window)
  return finish(w)
}

export const unmap_notify_event = (sequence, { event: source, window, fromConfigure = false }, little = true) => {
  const w = event(EVENT.UnmapNotify, 0, sequence, little)
  w.u32(source).u32(window).u8(fromConfigure ? 1 : 0).pad(3)
  return finish(w)
}

export const map_notify_event = (sequence, { event: source, window, overrideRedirect = false }, little = true) => {
  const w = event(EVENT.MapNotify, 0, sequence, little)
  w.u32(source).u32(window).u8(overrideRedirect ? 1 : 0).pad(3)
  return finish(w)
}

export const map_request_event = (sequence, { parent, window }, little = true) => {
  const w = event(EVENT.MapRequest, 0, sequence, little)
  w.u32(parent).u32(window)
  return finish(w)
}

export const reparent_notify_event = (sequence, { event: source, window, parent, x, y, overrideRedirect }, little = true) => {
  const w = event(EVENT.ReparentNotify, 0, sequence, little)
  w.u32(source).u32(window).u32(parent).i16(x).i16(y).u8(overrideRedirect ? 1 : 0).pad(11)
  return finish(w)
}

export const configure_notify_event = (sequence, { event: source, window, aboveSibling = 0, x, y, width, height, border, overrideRedirect = false }, little = true) => {
  const w = event(EVENT.ConfigureNotify, 0, sequence, little)
  w.u32(source).u32(window).u32(aboveSibling)
  w.i16(x).i16(y).u16(width).u16(height).u16(border)
  w.u8(overrideRedirect ? 1 : 0).pad(5)
  return finish(w)
}

export const configure_request_event = (sequence, { parent, window, sibling = 0, x, y, width, height, border, valueMask }, little = true) => {
  const w = event(EVENT.ConfigureRequest, 0, sequence, little)
  w.u32(parent).u32(window).u32(sibling)
  w.i16(x).i16(y).u16(width).u16(height).u16(border).u16(valueMask).pad(4)
  return finish(w)
}

export const gravity_notify_event = (sequence, { event: source, window, x, y }, little = true) => {
  const w = event(EVENT.GravityNotify, 0, sequence, little)
  w.u32(source).u32(window).i16(x).i16(y)
  return finish(w)
}

export const resize_request_event = (sequence, { window, width, height }, little = true) => {
  const w = event(EVENT.ResizeRequest, 0, sequence, little)
  w.u32(window).u16(width).u16(height)
  return finish(w)
}

export const circulate_notify_event = (sequence, { event: source, window, place }, little = true) => {
  const w = event(EVENT.CirculateNotify, 0, sequence, little)
  w.u32(source).u32(window).u8(place).pad(3)
  return finish(w)
}

export const circulate_request_event = (sequence, { parent, window, place }, little = true) => {
  const w = event(EVENT.CirculateRequest, 0, sequence, little)
  w.u32(parent).u32(window).u8(place).pad(3)
  return finish(w)
}

export const property_notify_event = (sequence, { window, atom, time, deleted }, little = true) => {
  const w = event(EVENT.PropertyNotify, 0, sequence, little)
  w.u32(window).u32(atom).u32(time).u8(deleted ? 1 : 0).pad(15)
  return finish(w)
}

export const selection_clear_event = (sequence, { time, owner, selection }, little = true) => {
  const w = event(EVENT.SelectionClear, 0, sequence, little)
  w.u32(time).u32(owner).u32(selection)
  return finish(w)
}

export const selection_request_event = (sequence, { time, owner, requestor, selection, target, property }, little = true) => {
  const w = event(EVENT.SelectionRequest, 0, sequence, little)
  w.u32(time).u32(owner).u32(requestor).u32(selection).u32(target).u32(property)
  return finish(w)
}

export const selection_notify_event = (sequence, { time, requestor, selection, target, property }, little = true) => {
  const w = event(EVENT.SelectionNotify, 0, sequence, little)
  w.u32(time).u32(requestor).u32(selection).u32(target).u32(property)
  return finish(w)
}

export const colormap_notify_event = (sequence, { window, colormap, isNew, state }, little = true) => {
  const w = event(EVENT.ColormapNotify, 0, sequence, little)
  w.u32(window).u32(colormap).u8(isNew ? 1 : 0).u8(state).pad(18)
  return finish(w)
}

export const client_message_event = (sequence, { window, type, format, data }, little = true) => {
  const w = event(EVENT.ClientMessage, format, sequence, little)
  w.u32(window).u32(type)
  if (format === 32) for (let i = 0; i < 5; i++) w.u32(data[i] ?? 0)
  else if (format === 16) for (let i = 0; i < 10; i++) w.u16(data[i] ?? 0)
  else for (let i = 0; i < 20; i++) w.u8(data[i] ?? 0)
  return finish(w)
}

export const mapping_notify_event = (sequence, { request, firstKeycode = 0, count = 1 }, little = true) => {
  const w = event(EVENT.MappingNotify, 0, sequence, little)
  w.u8(request).u8(firstKeycode).u8(count).pad(25)
  return finish(w)
}

export const shape_notify_event = (sequence, { event: code, kind, window, x, y, width, height, time, shaped }, little = true) => {
  const w = event(code, kind, sequence, little)
  w.u32(window).i16(x).i16(y).u16(width).u16(height).u32(time).u8(shaped ? 1 : 0).pad(11)
  return finish(w)
}

/**
 * GenericEvent is the envelope for XInput2, DRI3, PRESENT and every other
 * extension event. `payload` is written by the caller after the 32-byte header.
 */
export const generic_event = (sequence, { extension, eventType, body = () => {} }, little = true) => {
  const w = writer({ little, size: 64 })
  w.u8(EVENT.GenericEvent).u8(extension).u16(sequence)
  const length_at = w.length
  w.u32(0)
  w.u16(eventType).pad(22)
  body(w)
  w.align()
  w.patch_u32(length_at, w.length / 4 - 8)
  return w.finish()
}
