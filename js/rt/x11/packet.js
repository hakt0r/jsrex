// packet — the byte size of one X11 wire packet (request reply or event).

import { u32_at } from './codec.js'

const HEADER_BYTES = 32
const REPLY = 1
const GENERIC_EVENT = 35

export const packet_bytes = (packet) => {
  const type = packet[0]
  if (type === REPLY || type === GENERIC_EVENT) return HEADER_BYTES + u32_at(packet, 4) * 4
  return HEADER_BYTES
}
