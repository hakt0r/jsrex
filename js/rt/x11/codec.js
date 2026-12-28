// codec — little-endian primitives shared by the client request builders and
// event decoders. No state, no I/O.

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

export const view_of = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)

export const u16_at = (bytes, offset) => view_of(bytes).getUint16(offset, true)
export const u32_at = (bytes, offset) => view_of(bytes).getUint32(offset, true)
export const i16_at = (bytes, offset) => view_of(bytes).getInt16(offset, true)
export const i32_at = (bytes, offset) => view_of(bytes).getInt32(offset, true)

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

export const i32 = (value) => {
  const bytes = new Uint8Array(4)
  view_of(bytes).setInt32(0, value | 0, true)
  return bytes
}

export const pad_bytes = (length) => new Uint8Array(pad4(length))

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

export const property_data = (reply) => {
  const format = reply[1]
  const unit = format === 32 ? 4 : format === 16 ? 2 : 1
  const count = u32_at(reply, 16)
  const available = Math.min(count * unit, Math.max(0, reply.length - 32))
  return reply.subarray(32, 32 + available)
}

export const property_text = (reply, encoding = 'utf-8') => {
  const bytes = property_data(reply)
  const end = bytes.indexOf(0)
  return new TextDecoder(encoding).decode(end < 0 ? bytes : bytes.subarray(0, end))
}

export const property_u32_values = (reply) => {
  const data = property_data(reply)
  const count = Math.floor(data.length / 4)
  const values = []
  for (let index = 0; index < count; index++) values.push(u32_at(data, index * 4))
  return values
}
