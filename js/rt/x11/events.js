// events — request/event packet encoders and the minimal client event decoder.
// Parse results keep the numeric `type` plus named fields for every event the
// mesh client consumes.

import {
  concat,
  i16_at,
  request,
  u16_at,
  u32,
  u32_at,
  u8,
  u16,
  view_of,
} from './codec.js'
import { CORE } from './server/protocol/opcodes.js'

export { packet_bytes } from './packet.js'

const HEADER_BYTES = 32
const CLIENT_MESSAGE = 33
const GENERIC_EVENT = 35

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
  request(CORE.SendEvent, propagate ? 1 : 0, concat([u32(destination), u32(event_mask), event]))

const fixed_event = (type, detail, length = HEADER_BYTES) => {
  const bytes = new Uint8Array(length)
  const view = view_of(bytes)
  view.setUint8(0, type)
  view.setUint8(1, detail)
  return { bytes, view }
}

export const selection_request_event = ({ time = 0, owner, requestor, selection, target, property }) => {
  const { bytes, view } = fixed_event(30, 0)
  view.setUint32(4, time >>> 0, true)
  view.setUint32(8, owner >>> 0, true)
  view.setUint32(12, requestor >>> 0, true)
  view.setUint32(16, selection >>> 0, true)
  view.setUint32(20, target >>> 0, true)
  view.setUint32(24, property >>> 0, true)
  return bytes
}

export const selection_clear_event = ({ time = 0, owner, selection }) => {
  const { bytes, view } = fixed_event(29, 0)
  view.setUint32(4, time >>> 0, true)
  view.setUint32(8, owner >>> 0, true)
  view.setUint32(12, selection >>> 0, true)
  return bytes
}

export const selection_notify_event = ({ time = 0, requestor, selection, target, property }) => {
  const { bytes, view } = fixed_event(31, 0)
  view.setUint32(4, time >>> 0, true)
  view.setUint32(8, requestor >>> 0, true)
  view.setUint32(12, selection >>> 0, true)
  view.setUint32(16, target >>> 0, true)
  view.setUint32(20, property >>> 0, true)
  return bytes
}

const message_data = (packet) => {
  const format = packet[1]
  if (format === 16) return Array.from({ length: 10 }, (_, index) => u16_at(packet, 12 + index * 2))
  if (format === 8) return Array.from(packet.subarray(12, 32))
  return Array.from({ length: 5 }, (_, index) => u32_at(packet, 12 + index * 4))
}

const parse_damage = (packet) => {
  const x = i16_at(packet, 16)
  const y = i16_at(packet, 18)
  const width = u16_at(packet, 20)
  const height = u16_at(packet, 22)
  const geometry = {
    x: i16_at(packet, 24), y: i16_at(packet, 26), width: u16_at(packet, 28), height: u16_at(packet, 30),
  }
  return {
    type: packet[0],
    kind: 'damage',
    level: packet[1],
    sequence: u16_at(packet, 2),
    drawable: u32_at(packet, 4),
    window: u32_at(packet, 4),
    damage: u32_at(packet, 8),
    time: u32_at(packet, 12),
    timestamp: u32_at(packet, 12),
    x, y, width, height,
    area: { x, y, width, height },
    rect: { x, y, w: width, h: height },
    geometry,
  }
}

const parse_core_event = (packet) => {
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
  if (type === 9 || type === 10) {
    return {
      type, detail: packet[1], window: u32_at(packet, 4), event: u32_at(packet, 4),
      mode: packet[8], time: 0,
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
  if (type === 19) return { type, event: u32_at(packet, 4), window: u32_at(packet, 8), override_redirect: packet[12] === 1 }
  if (type === 22) {
    return {
      type, event: u32_at(packet, 4), window: u32_at(packet, 8), above: u32_at(packet, 12),
      x: i16_at(packet, 16), y: i16_at(packet, 18), width: u16_at(packet, 20), height: u16_at(packet, 22),
      border_width: u16_at(packet, 24), override_redirect: packet[26] === 1,
    }
  }
  if (type === 28) {
    return {
      type, window: u32_at(packet, 4), event: u32_at(packet, 4), atom: u32_at(packet, 8),
      time: u32_at(packet, 12), state: packet[16], deleted: packet[16] === 1,
    }
  }
  if (type === 29) {
    return {
      type, time: u32_at(packet, 4), owner: u32_at(packet, 8), selection: u32_at(packet, 12),
    }
  }
  if (type === 30) {
    return {
      type, time: u32_at(packet, 4), owner: u32_at(packet, 8), requestor: u32_at(packet, 12),
      selection: u32_at(packet, 16), target: u32_at(packet, 20), property: u32_at(packet, 24),
    }
  }
  if (type === 31) {
    return {
      type, time: u32_at(packet, 4), requestor: u32_at(packet, 8), selection: u32_at(packet, 12),
      target: u32_at(packet, 16), property: u32_at(packet, 20),
    }
  }
  if (type === GENERIC_EVENT) {
    return {
      type, extension: packet[1], sequence: u16_at(packet, 2), length: u32_at(packet, 4),
      event_type: u16_at(packet, 8), raw: packet,
    }
  }
  if (type === 0) {
    return { type, code: packet[1], sequence: u16_at(packet, 2), value: u32_at(packet, 4) }
  }
  if (type === 1) return { type, sequence: u16_at(packet, 2), length: u32_at(packet, 4) }
  return { type }
}

export const parse_event = (packet, options = {}) => {
  if (options.damage_first_event !== undefined && packet[0] === options.damage_first_event) {
    return parse_damage(packet)
  }
  return parse_core_event(packet)
}
