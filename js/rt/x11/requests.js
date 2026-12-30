// requests — core X11 wire requests, replies and event packet builders for
// the client surface. Every function returns bytes; replies are parsed here.

import {
  concat,
  i16,
  pad4,
  request,
  u8,
  u16,
  u32,
  u16_at,
  u32_at,
  i16_at,
} from './codec.js'
import { ATOM, CORE, PROP_MODE } from './server/protocol/opcodes.js'


const HEADER_BYTES = 32
const CLIENT_MESSAGE = 33
const GENERIC_EVENT = 35
const WINDOW_CLASS_INPUT_OUTPUT = 1
const FORMAT_ZPIXMAP = 2
const CW_EVENT_MASK = 0x0800
const CW_BACK_PIXEL = 0x0002
const CW_COLORMAP = 0x2000
const CW = Object.freeze({
  x: 1,
  y: 2,
  width: 4,
  height: 8,
  border_width: 16,
  sibling: 32,
  stack_mode: 64,
})
const GRAB_MODE_ASYNC = 1
const MAX_REQUEST_WORDS = 65535

export const CW_OVERRIDE_REDIRECT = 0x0200

export const EVENT_MASK = Object.freeze({
  KEY_PRESS: 1 << 0,
  KEY_RELEASE: 1 << 1,
  BUTTON_PRESS: 1 << 2,
  BUTTON_RELEASE: 1 << 3,
  ENTER_WINDOW: 1 << 4,
  LEAVE_WINDOW: 1 << 5,
  POINTER_MOTION: 1 << 6,
  BUTTON_MOTION: 1 << 13,
  KEYMAP_STATE: 1 << 14,
  EXPOSURE: 1 << 15,
  VISIBILITY_CHANGE: 1 << 16,
  STRUCTURE_NOTIFY: 1 << 17,
  RESIZE_REDIRECT: 1 << 18,
  SUBSTRUCTURE_NOTIFY: 1 << 19,
  SUBSTRUCTURE_REDIRECT: 1 << 20,
  FOCUS_CHANGE: 1 << 21,
  PROPERTY_CHANGE: 1 << 22,
  COLORMAP_CHANGE: 1 << 23,
  OWNER_GRAB_BUTTON: 1 << 24,
})

export const IMAGE_FORMAT = Object.freeze({
  XYBitmap: 0,
  XYPixmap: 1,
  ZPixmap: 2,
})

export const EVENT = Object.freeze({
  Error: 0,
  Reply: 1,
  KeyPress: 2,
  KeyRelease: 3,
  ButtonPress: 4,
  ButtonRelease: 5,
  MotionNotify: 6,
  EnterNotify: 7,
  LeaveNotify: 8,
  FocusIn: 9,
  FocusOut: 10,
  Expose: 12,
  DestroyNotify: 17,
  UnmapNotify: 18,
  MapNotify: 19,
  ConfigureNotify: 22,
  PropertyNotify: 28,
  SelectionClear: 29,
  SelectionRequest: 30,
  SelectionNotify: 31,
  ClientMessage: 33,
  GenericEvent: 35,
})

export const named_body = (name) => {
  const bytes = new TextEncoder().encode(name)
  return concat([u16(bytes.length), u16(0), bytes, new Uint8Array(pad4(bytes.length))])
}

export const create_window = ({
  window, parent, x = 0, y = 0, width, height, border = 0,
  background = 0, override_redirect, event_mask, visual = 0, colormap, depth = 0,
}) => {
  let mask = CW_BACK_PIXEL
  const fields = [u32(background)]
  if (override_redirect !== undefined) {
    mask |= CW_OVERRIDE_REDIRECT
    fields.push(u32(override_redirect ? 1 : 0))
  }
  if (event_mask !== undefined) {
    mask |= CW_EVENT_MASK
    fields.push(u32(event_mask >>> 0))
  }
  if (colormap !== undefined) {
    mask |= CW_COLORMAP
    fields.push(u32(colormap))
  }
  return request(CORE.CreateWindow, depth, concat([
    u32(window), u32(parent), i16(x), i16(y), u16(width), u16(height), u16(border),
    u16(WINDOW_CLASS_INPUT_OUTPUT), u32(visual), u32(mask), ...fields,
  ]))
}

export const create_colormap = ({ colormap, window, visual }) =>
  request(CORE.CreateColormap, 0, concat([u32(colormap), u32(window), u32(visual)]))

export const map_window = (window) => request(CORE.MapWindow, 0, u32(window))
export const unmap_window = (window) => request(CORE.UnmapWindow, 0, u32(window))
export const destroy_window = (window) => request(CORE.DestroyWindow, 0, u32(window))

export const reparent_window = (window, parent, x = 0, y = 0) =>
  request(CORE.ReparentWindow, 0, concat([u32(window), u32(parent), i16(x), i16(y)]))

export const change_window_attributes = (window, value_mask, values) =>
  request(CORE.ChangeWindowAttributes, 0, concat([u32(window), u32(value_mask), ...values.map(u32)]))

export const select_input = (window, mask) => change_window_attributes(window, CW_EVENT_MASK, [mask])

export const grab_keyboard = ({ window, owner_events = false, time = 0 }) =>
  request(CORE.GrabKeyboard, owner_events ? 1 : 0, concat([
    u32(window), u32(time),
    Uint8Array.from([GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, 0, 0]),
  ]))

export const ungrab_keyboard = (time = 0) => request(CORE.UngrabKeyboard, 0, u32(time))

export const grab_pointer = ({
  window, owner_events = false, event_mask = 0, pointer_mode = 1, keyboard_mode = 1,
  confine_to = 0, cursor = 0, time = 0,
}) =>
  request(CORE.GrabPointer, owner_events ? 1 : 0, concat([
    u32(window), u16(event_mask), u8(pointer_mode), u8(keyboard_mode),
    u32(confine_to), u32(cursor), u32(time),
  ]))

export const ungrab_pointer = (time = 0) => request(CORE.UngrabPointer, 0, u32(time))

export const get_keyboard_mapping = (first, count) =>
  request(CORE.GetKeyboardMapping, 0, Uint8Array.from([first, count, 0, 0]))

export const keyboard_mapping = (reply) => {
  const per = reply[1]
  const keysyms = []
  for (let index = 0; index * 4 + 4 <= reply.length - HEADER_BYTES; index += 1) {
    keysyms.push(u32_at(reply, HEADER_BYTES + index * 4))
  }
  return { per, keysyms }
}

export const configure_window = (window, values = {}) => {
  const fields = []
  let mask = 0
  const add = (bit, value) => {
    mask |= bit
    fields.push(u32(value))
  }
  if (values.x !== undefined) add(CW.x, values.x)
  if (values.y !== undefined) add(CW.y, values.y)
  if (values.width !== undefined) add(CW.width, values.width)
  if (values.height !== undefined) add(CW.height, values.height)
  if (values.border_width !== undefined) add(CW.border_width, values.border_width)
  if (values.sibling !== undefined) add(CW.sibling, values.sibling)
  if (values.stack_mode !== undefined) add(CW.stack_mode, values.stack_mode)
  return request(CORE.ConfigureWindow, 0, concat([u32(window), u16(mask), u16(0), ...fields]))
}

export const set_selection_owner = ({ window, selection, time = 0 }) =>
  request(CORE.SetSelectionOwner, 0, concat([u32(window), u32(selection), u32(time)]))

export const get_selection_owner = (selection) => request(CORE.GetSelectionOwner, 0, u32(selection))

export const convert_selection = ({ requestor, selection, target, property, time = 0 }) =>
  request(CORE.ConvertSelection, 0, concat([u32(requestor), u32(selection), u32(target), u32(property), u32(time)]))

export const get_property = ({ window, property, type = 0, offset = 0, length = 0, delete: remove = false }) =>
  request(CORE.GetProperty, remove ? 1 : 0, concat([
    u32(window), u32(property), u32(type), u32(offset), u32(length),
  ]))

export const change_property_bytes = ({ window, property, type, format = 8, data = new Uint8Array(0), mode = PROP_MODE.Replace }) => {
  const unit = format === 32 ? 4 : format === 16 ? 2 : 1
  const count = Math.floor(data.length / unit)
  const padded = data.length + pad4(data.length)
  const body = new Uint8Array(padded)
  body.set(data, 0)
  return request(CORE.ChangeProperty, mode, concat([
    u32(window), u32(property), u32(type),
    new Uint8Array([format, 0, 0, 0]), u32(count), body,
  ]))
}

export const change_property_string = (window, property, type, text) => {
  const bytes = new TextEncoder().encode(text)
  return change_property_bytes({ window, property, type, format: 8, data: bytes })
}

export const change_property_u32 = (window, property, type, values) => {
  const data = new Uint8Array(values.length * 4)
  const view = new DataView(data.buffer)
  values.forEach((value, index) => view.setUint32(index * 4, value >>> 0, true))
  return change_property_bytes({ window, property, type, format: 32, data })
}

export const delete_property = (window, property) =>
  request(CORE.DeleteProperty, 0, concat([u32(window), u32(property)]))

export const create_gc = (gc, drawable) => request(CORE.CreateGC, 0, concat([u32(gc), u32(drawable), u32(0)]))

export const query_extension = (name) => request(CORE.QueryExtension, 0, named_body(name))

export const query_extension_reply = (reply) => ({
  present: reply[8] === 1,
  major: reply[9],
  first_event: reply[10],
  first_error: reply[11],
})

export const intern_atom = (name) => request(CORE.InternAtom, 0, named_body(name))

export const get_input_focus = () => request(CORE.GetInputFocus, 0, new Uint8Array(0))

export const set_input_focus = ({ window, revert_to = 2, time = 0 }) =>
  request(CORE.SetInputFocus, revert_to, concat([u32(window), u32(time)]))

export const warp_pointer = ({
  src = 0, dst = 0, src_x = 0, src_y = 0, src_width = 0, src_height = 0, dst_x = 0, dst_y = 0,
}) =>
  request(CORE.WarpPointer, 0, concat([
    u32(src), u32(dst), i16(src_x), i16(src_y), u16(src_width), u16(src_height), i16(dst_x), i16(dst_y),
  ]))

export const query_pointer = (window) => request(CORE.QueryPointer, 0, u32(window))

export const translate_coordinates = ({ src, dst, src_x = 0, src_y = 0 }) =>
  request(CORE.TranslateCoordinates, 0, concat([u32(src), u32(dst), i16(src_x), i16(src_y)]))

export const put_image = ({ drawable, gc, width, height, dst_x = 0, dst_y, depth, bytes }) =>
  request(CORE.PutImage, FORMAT_ZPIXMAP, concat([
    u32(drawable), u32(gc), u16(width), u16(height), i16(dst_x), i16(dst_y),
    new Uint8Array([0, depth, 0, 0]), bytes,
  ]))

export const get_image = ({ drawable, x = 0, y = 0, width, height, plane_mask = 0xffffffff, format = IMAGE_FORMAT.ZPixmap }) =>
  request(CORE.GetImage, format, concat([
    u32(drawable), i16(x), i16(y), u16(width), u16(height), u32(plane_mask),
  ]))

export const query_tree = (window) => request(CORE.QueryTree, 0, u32(window))
export const get_geometry = (drawable) => request(CORE.GetGeometry, 0, u32(drawable))
export const get_window_attributes = (window) => request(CORE.GetWindowAttributes, 0, u32(window))

export const parse_get_image = (reply) => ({
  depth: reply[1],
  visual: u32_at(reply, 8),
  data: reply.subarray(HEADER_BYTES),
})

export const parse_query_tree = (reply) => {
  const count = u16_at(reply, 16)
  const children = []
  for (let index = 0; index < count; index++) children.push(u32_at(reply, HEADER_BYTES + index * 4))
  return { root: u32_at(reply, 8), parent: u32_at(reply, 12), children }
}

export const parse_geometry = (reply) => ({
  depth: reply[1],
  root: u32_at(reply, 8),
  x: i16_at(reply, 12),
  y: i16_at(reply, 14),
  width: u16_at(reply, 16),
  height: u16_at(reply, 18),
  border: u16_at(reply, 20),
})

export const parse_window_attributes = (reply) => ({
  visual: u32_at(reply, 8),
  class: u16_at(reply, 12),
  backing_store: reply[1],
  map_state: reply[26],
  override_redirect: reply[27] === 1,
  colormap: u32_at(reply, 28),
  all_event_masks: u32_at(reply, 32),
  your_event_mask: u32_at(reply, 36),
})

export const parse_translate_coordinates = (reply) => ({
  child: u32_at(reply, 8),
  x: i16_at(reply, 12),
  y: i16_at(reply, 14),
})

export const parse_query_pointer = (reply) => ({
  same_screen: reply[1] === 1,
  root: u32_at(reply, 8),
  child: u32_at(reply, 12),
  root_x: i16_at(reply, 16),
  root_y: i16_at(reply, 18),
  x: i16_at(reply, 20),
  y: i16_at(reply, 22),
  mask: u16_at(reply, 24),
})

const property_values = (reply, format, count) => {
  const available = Math.floor((reply.length - HEADER_BYTES) / (format === 32 ? 4 : format === 16 ? 2 : 1))
  const total = Math.min(count, available)
  if (format === 16) return Array.from({ length: total }, (_, index) => u16_at(reply, HEADER_BYTES + index * 2))
  if (format === 8) return Array.from(reply.subarray(HEADER_BYTES, HEADER_BYTES + total))
  return Array.from({ length: total }, (_, index) => u32_at(reply, HEADER_BYTES + index * 4))
}

export const parse_property = (reply) => ({
  format: reply[1],
  type: u32_at(reply, 8),
  bytes_after: u32_at(reply, 12),
  count: u32_at(reply, 16),
  values: property_values(reply, reply[1], u32_at(reply, 16)),
})

export const selection_owner = (reply) => u32_at(reply, 8)

export const grab_pointer_status = (reply) => reply[1]

export const pad_request = (length) => Math.max(0, length) + pad4(length)

export { MAX_REQUEST_WORDS, CLIENT_MESSAGE, GENERIC_EVENT, ATOM }
