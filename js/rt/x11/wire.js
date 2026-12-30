// wire — the rt:x11 client wire surface: setup handshake plus re-exports of
// the codec primitives, core/extension request builders and event decoder.

import { concat, i32_at, pad4, request, u16, u16_at, u32, u32_at, view_of } from './codec.js'
import { COOKIE_NAME, normalize_auth } from './auth.js'

export * from './codec.js'
export * from './requests.js'
export * from './extensions.js'
export * from './events.js'

const SETUP_MAGIC = 0x6c
const SETUP_VERSION = 11
const SETUP_PREFIX_BYTES = 8
const MAX_REQUEST_WORDS = 65535
const encoder = new TextEncoder()

export const setup_request = (auth = null) => {
  const record = normalize_auth(auth)
  if (record === null) {
    const bytes = new Uint8Array(12)
    const view = view_of(bytes)
    view.setUint8(0, SETUP_MAGIC)
    view.setUint16(2, SETUP_VERSION, true)
    return bytes
  }
  const name = encoder.encode(record.name)
  const data = record.data
  if (name.length > 65535 || data.length > 65535) throw new Error('x11: setup auth block is too large')
  const name_pad = pad4(name.length)
  const data_pad = pad4(data.length)
  const bytes = new Uint8Array(12 + name.length + name_pad + data.length + data_pad)
  const view = view_of(bytes)
  view.setUint8(0, SETUP_MAGIC)
  view.setUint16(2, SETUP_VERSION, true)
  view.setUint16(6, name.length, true)
  view.setUint16(8, data.length, true)
  bytes.set(name, 12)
  bytes.set(data, 12 + name.length + name_pad)
  return bytes
}

const visual_at = (reply, at) => ({
  id: u32_at(reply, at),
  class: reply[at + 4],
  bitsPerPixel: reply[at + 5],
  colormapEntries: u16_at(reply, at + 6),
  redMask: u32_at(reply, at + 8),
  greenMask: u32_at(reply, at + 12),
  blueMask: u32_at(reply, at + 16),
})
const depths_at = (reply, start, count) => {
  const depths = []
  let at = start
  for (let index = 0; index < count; index += 1) {
    if (at + 8 > reply.length) throw new Error('x11: the connection setup is truncated')
    const depth = reply[at], visuals = u16_at(reply, at + 2)
    at += 8
    const list = []
    for (let which = 0; which < visuals; which += 1) {
      if (at + 24 > reply.length) throw new Error('x11: the connection setup is truncated')
      list.push(visual_at(reply, at))
      at += 24
    }
    depths.push({ depth, visuals: list })
  }
  return depths
}

export const parse_setup = (reply) => {
  if (reply[0] !== 1) {
    const reason_length = reply[1] ?? 0
    const reason = reply.length >= 8 + reason_length
      ? new TextDecoder().decode(reply.subarray(8, 8 + reason_length))
      : ''
    throw new Error(`x11: the server rejected the connection setup${reason === '' ? '' : `: ${reason}`}`)
  }
  if (reply.length < 40) throw new Error('x11: the connection setup is truncated')
  const vendor_length = u16_at(reply, 24)
  const formats = reply[29]
  const after_vendor = 40 + vendor_length + pad4(vendor_length)
  const screen = after_vendor + formats * 8
  if (reply[28] < 1) throw new Error('x11: the server advertises no screens')
  if (screen + 40 > reply.length) throw new Error('x11: the connection setup is truncated')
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
    depths: depths_at(reply, screen + 40, reply[screen + 39]),
    image_byte_order: reply[30],
    min_keycode: reply[34],
    max_keycode: reply[35],
  }
}

export { COOKIE_NAME, SETUP_PREFIX_BYTES }

const next_packet_bytes = (packet) => {
  const type = packet[0]
  return type === 1 || type === 35 ? 32 + u32_at(packet, 4) * 4 : 32
}

export const read_setup_packet = async (channel) => {
  const prefix = await channel.receive(SETUP_PREFIX_BYTES)
  const words = prefix[6] | (prefix[7] << 8)
  return words === 0 ? prefix : concat([prefix, await channel.receive(words * 4)])
}

const CONFIGURE_BITS = Object.freeze({
  x: 1, y: 2, width: 4, height: 8, border_width: 16, sibling: 32, stack_mode: 64,
})

export const configure_window = (window, values = {}) => {
  const fields = []
  let mask = 0
  const add = (bit, value) => {
    mask |= bit
    fields.push(u32(value))
  }
  if (values.x !== undefined) add(CONFIGURE_BITS.x, values.x)
  if (values.y !== undefined) add(CONFIGURE_BITS.y, values.y)
  if (values.width !== undefined) add(CONFIGURE_BITS.width, values.width)
  if (values.height !== undefined) add(CONFIGURE_BITS.height, values.height)
  if (values.border_width !== undefined) add(CONFIGURE_BITS.border_width, values.border_width)
  if (values.sibling !== undefined) add(CONFIGURE_BITS.sibling, values.sibling)
  if (values.stack_mode !== undefined) add(CONFIGURE_BITS.stack_mode, values.stack_mode)
  return request(12, 0, concat([u32(window), u16(mask), u16(0), ...fields]))
}

export const damage_query_version_reply = (reply) => ({
  major: u32_at(reply, 8),
  minor: u32_at(reply, 12),
})

export const parse_xi_query_pointer = (reply) => ({
  root: u32_at(reply, 8),
  child: u32_at(reply, 12),
  root_x: i32_at(reply, 16) / 65536,
  root_y: i32_at(reply, 20) / 65536,
  win_x: i32_at(reply, 24) / 65536,
  win_y: i32_at(reply, 28) / 65536,
  same_screen: reply[32] === 1,
  buttons: u32_at(reply, 56),
})

export { next_packet_bytes }
