const OP = Object.freeze({
  create_window: 1,
  change_window_attributes: 2,
  destroy_window: 4,
  reparent_window: 7,
  map_window: 8,
  unmap_window: 10,
  configure_window: 12,
  intern_atom: 16,
  change_property: 18,
  get_property: 20,
  set_selection_owner: 22,
  get_selection_owner: 23,
  send_event: 25,
  get_input_focus: 43,
  grab_keyboard: 31,
  ungrab_keyboard: 32,
  get_keyboard_mapping: 101,
  query_extension: 98,
  create_gc: 55,
  put_image: 72,
  no_operation: 127,
})

export const EVENT_MASK = Object.freeze({
  KEY_PRESS: 1 << 0,
  KEY_RELEASE: 1 << 1,
  BUTTON_PRESS: 1 << 2,
  BUTTON_RELEASE: 1 << 3,
  POINTER_MOTION: 1 << 6,
  LEAVE_WINDOW: 1 << 11,
  EXPOSURE: 1 << 15,
  STRUCTURE_NOTIFY: 1 << 17,
  SUBSTRUCTURE_NOTIFY: 1 << 19,
})

const CW = Object.freeze({
  x: 1,
  y: 2,
  width: 4,
  height: 8,
  border_width: 16,
  sibling: 32,
  stack_mode: 64,
})
const CW_EVENT_MASK = 0x0800
export const CW_OVERRIDE_REDIRECT = 0x0200
const GRAB_MODE_ASYNC = 1
const HEADER_BYTES = 32
const CLIENT_MESSAGE = 33
const GENERIC_EVENT = 35
const WINDOW_CLASS_INPUT_OUTPUT = 1
const FORMAT_ZPIXMAP = 2
const CW_BACK_PIXEL = 0x0002
const SETUP_MAGIC = 0x6c
const SETUP_VERSION = 11
const MAX_REQUEST_WORDS = 65535

export const pad4 = (length) => (4 - (length & 3)) & 3

export const request_length = (words) => Math.max(1, words) * 4

export const concat = (parts) => {
  const total = parts.reduce((sum, part) => sum + part.length, 0)
  const out = new Uint8Array(total)
  let offset = 0
  for (const part of parts) {
    out.set(part, offset)
    offset += part.length
  }
  return out
}

const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

export const u16_at = (bytes, offset) => view_of(bytes).getUint16(offset, true)
export const u32_at = (bytes, offset) => view_of(bytes).getUint32(offset, true)
export const i16_at = (bytes, offset) => view_of(bytes).getInt16(offset, true)

export const u8 = (value) => Uint8Array.of(value & 0xff)

export const u16 = (value) => {
  const bytes = new Uint8Array(2)
  view_of(bytes).setUint16(0, value & 0xffff, true)
  return bytes
}

export const i16 = (value) => {
  const bytes = new Uint8Array(2)
  view_of(bytes).setInt16(0, value, true)
  return bytes
}

export const u32 = (value) => {
  const bytes = new Uint8Array(4)
  view_of(bytes).setUint32(0, value >>> 0, true)
  return bytes
}

export const request = (opcode, data, body) => {
  const length = (4 + body.length + 3) & ~3
  const bytes = new Uint8Array(length)
  const view = view_of(bytes)
  view.setUint8(0, opcode)
  view.setUint8(1, data)
  view.setUint16(2, length >> 2, true)
  bytes.set(body, 4)
  return bytes
}

export const setup_request = () => {
  const bytes = new Uint8Array(12)
  const view = view_of(bytes)
  view.setUint8(0, SETUP_MAGIC)
  view.setUint16(2, SETUP_VERSION, true)
  return bytes
}

export const parse_setup = (reply) => {
  if (reply[0] !== 1) throw new Error('x11: the server rejected the connection setup')
  if (reply.length < 40) throw new Error('x11: the connection setup is truncated')
  const vendor_length = u16_at(reply, 24)
  const formats = reply[29]
  const after_vendor = 40 + vendor_length + pad4(vendor_length)
  const screen = after_vendor + formats * 8
  if (reply[28] < 1) throw new Error('x11: the server advertises no screens')
  return {
    id_base: u32_at(reply, 12),
    id_mask: u32_at(reply, 16),
    max_request: u16_at(reply, 26) || MAX_REQUEST_WORDS,
    root: u32_at(reply, screen),
    width: u16_at(reply, screen + 20),
    height: u16_at(reply, screen + 22),
    depth: reply[screen + 38],
    screen: 0,
    visual: u32_at(reply, screen + 32),
  }
}

export const create_window = ({ window, parent, x = 0, y = 0, width, height, border = 0, background = 0 }) =>
  request(OP.create_window, 0, concat([
    u32(window), u32(parent), i16(x), i16(y), u16(width), u16(height), u16(border),
    u16(WINDOW_CLASS_INPUT_OUTPUT), u32(0), u32(CW_BACK_PIXEL), u32(background),
  ]))

export const map_window = (window) => request(OP.map_window, 0, u32(window))

export const unmap_window = (window) => request(OP.unmap_window, 0, u32(window))

export const destroy_window = (window) => request(OP.destroy_window, 0, u32(window))

export const reparent_window = (window, parent, x = 0, y = 0) =>
  request(OP.reparent_window, 0, concat([u32(window), u32(parent), i16(x), i16(y)]))

export const change_window_attributes = (window, value_mask, values) =>
  request(OP.change_window_attributes, 0, concat([u32(window), u32(value_mask), ...values.map(u32)]))

export const select_input = (window, mask) => change_window_attributes(window, CW_EVENT_MASK, [mask])

export const grab_keyboard = ({ window, owner_events = false, time = 0 }) =>
  request(OP.grab_keyboard, owner_events ? 1 : 0, concat([
    u32(window), u32(time),
    Uint8Array.from([GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, 0, 0]),
  ]))

export const ungrab_keyboard = (time = 0) => request(OP.ungrab_keyboard, 0, u32(time))

export const get_keyboard_mapping = (first, count) =>
  request(OP.get_keyboard_mapping, 0, Uint8Array.from([first, count, 0, 0]))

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
  const add = (bit, bytes) => {
    mask |= bit
    fields.push(bytes)
  }
  if (values.x !== undefined) add(CW.x, i16(values.x))
  if (values.y !== undefined) add(CW.y, i16(values.y))
  if (values.width !== undefined) add(CW.width, u32(values.width))
  if (values.height !== undefined) add(CW.height, u32(values.height))
  if (values.border_width !== undefined) add(CW.border_width, u32(values.border_width))
  if (values.sibling !== undefined) add(CW.sibling, u32(values.sibling))
  if (values.stack_mode !== undefined) add(CW.stack_mode, u32(values.stack_mode))
  return request(OP.configure_window, 0, concat([u32(window), u16(mask), u16(0), ...fields]))
}

export const set_selection_owner = ({ window, selection, time = 0 }) =>
  request(OP.set_selection_owner, 0, concat([u32(window), u32(selection), u32(time)]))

export const get_selection_owner = (selection) => request(OP.get_selection_owner, 0, u32(selection))

export const get_property = ({ window, property, type = 0, offset = 0, length = 0, delete: remove = false }) =>
  request(OP.get_property, remove ? 1 : 0, concat([
    u32(window), u32(property), u32(type), u32(offset), u32(length),
  ]))

export const create_gc = (gc, drawable) => request(OP.create_gc, 0, concat([u32(gc), u32(drawable), u32(0)]))

const named_body = (name) => {
  const bytes = new TextEncoder().encode(name)
  return concat([u16(bytes.length), u16(0), bytes, new Uint8Array(pad4(bytes.length))])
}

export const query_extension = (name) => request(OP.query_extension, 0, named_body(name))

export const query_extension_reply = (reply) => ({
  present: reply[8] === 1,
  major: reply[9],
  first_event: reply[10],
  first_error: reply[11],
})

export const intern_atom = (name) => request(OP.intern_atom, 0, named_body(name))

export const change_property_string = (window, property, type, text) => {
  const bytes = new TextEncoder().encode(text)
  return request(OP.change_property, 0, concat([
    u32(window), u32(property), u32(type),
    new Uint8Array([8, 0, 0, 0]), u32(bytes.length), bytes, new Uint8Array(pad4(bytes.length)),
  ]))
}

export const change_property_u32 = (window, property, type, values) =>
  request(OP.change_property, 0, concat([
    u32(window), u32(property), u32(type),
    new Uint8Array([32, 0, 0, 0]), u32(values.length), ...values.map(u32),
  ]))

export const get_input_focus = () => request(OP.get_input_focus, 0, new Uint8Array(0))

export const put_image = ({ drawable, gc, width, height, dst_y, depth, bytes }) =>
  request(OP.put_image, FORMAT_ZPIXMAP, concat([
    u32(drawable), u32(gc), u16(width), u16(height), i16(0), i16(dst_y),
    new Uint8Array([0, depth, 0, 0]), bytes,
  ]))

const encode_message_data = (format, data) => {
  const bytes = new Uint8Array(20)
  const view = view_of(bytes)
  if (format === 16) data.forEach((value, index) => view.setUint16(index * 2, value & 0xffff, true))
  else if (format === 8) bytes.set(Uint8Array.from(data))
  else data.forEach((value, index) => view.setUint32(index * 4, value >>> 0, true))
  return bytes
}

export const client_message = ({ window, type, format = 32, data = [] }) => {
  const bytes = new Uint8Array(32)
  const view = view_of(bytes)
  view.setUint8(0, CLIENT_MESSAGE)
  view.setUint8(1, format)
  view.setUint32(4, window, true)
  view.setUint32(8, type, true)
  bytes.set(encode_message_data(format, data), 12)
  return bytes
}

export const send_event = ({ destination, event_mask = 0, propagate = false, event }) =>
  request(OP.send_event, propagate ? 1 : 0, concat([u32(destination), u32(event_mask), event]))

const message_data = (packet) => {
  const format = packet[1]
  if (format === 16) return Array.from({ length: 10 }, (_, index) => u16_at(packet, 12 + index * 2))
  if (format === 8) return Array.from(packet.subarray(12, 32))
  return Array.from({ length: 5 }, (_, index) => u32_at(packet, 12 + index * 4))
}

export const packet_bytes = (packet) => {
  const type = packet[0]
  return type === 1 || type === GENERIC_EVENT ? HEADER_BYTES + u32_at(packet, 4) * 4 : HEADER_BYTES
}

export const parse_event = (packet) => {
  const type = packet[0]
  if (type === CLIENT_MESSAGE) {
    return {
      type, window: u32_at(packet, 4), message_type: u32_at(packet, 8),
      format: packet[1], data: message_data(packet),
    }
  }
  if (type === 4 || type === 5 || type === 6 || type === 7 || type === 8) {
    return {
      type, detail: packet[1], time: u32_at(packet, 4), root: u32_at(packet, 8), window: u32_at(packet, 12),
      child: u32_at(packet, 16), root_x: i16_at(packet, 20), root_y: i16_at(packet, 22),
      x: i16_at(packet, 24), y: i16_at(packet, 26), state: u16_at(packet, 28),
    }
  }
  if (type === 2 || type === 3) {
    return {
      type, keycode: packet[1], time: u32_at(packet, 4), root: u32_at(packet, 8),
      window: u32_at(packet, 12), child: u32_at(packet, 16),
      root_x: i16_at(packet, 20), root_y: i16_at(packet, 22),
      x: i16_at(packet, 24), y: i16_at(packet, 26), state: u16_at(packet, 28),
    }
  }
  if (type === 12) {
    return {
      type, window: u32_at(packet, 4), x: u16_at(packet, 8), y: u16_at(packet, 10),
      width: u16_at(packet, 12), height: u16_at(packet, 14), count: u16_at(packet, 16),
    }
  }
  if (type === 17) return { type, event: u32_at(packet, 4), window: u32_at(packet, 8) }
  if (type === 18) return { type, event: u32_at(packet, 4), window: u32_at(packet, 8), from_configure: packet[12] }
  if (type === 22) {
    return {
      type, event: u32_at(packet, 4), window: u32_at(packet, 8), above: u32_at(packet, 12),
      x: i16_at(packet, 16), y: i16_at(packet, 18), width: u16_at(packet, 20), height: u16_at(packet, 22),
      border_width: u16_at(packet, 24), override_redirect: packet[26],
    }
  }
  if (type === 0) {
    return { type, code: packet[1], sequence: u16_at(packet, 2), value: u32_at(packet, 4) }
  }
  if (type === 1) return { type, sequence: u16_at(packet, 2), length: u32_at(packet, 4) }
  return { type }
}

export const selection_owner = (reply) => u32_at(reply, 8)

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
