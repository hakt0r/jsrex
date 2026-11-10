// reader — a bounds-checked cursor over a request packet. No server state.

const text = new TextDecoder()

/**
 * Create a reader for `bytes`.
 *
 * `little` selects the byte order declared by the client at setup. The cursor
 * is exposed as `position`; reading past the end is a `RangeError`, which the
 * connection turns into a `BadLength` error.
 */
export const reader = (bytes, little = true) => {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let position = 0

  const require_bytes = (count) => {
    if (count < 0 || position + count > view.byteLength) {
      throw new RangeError(`packet underrun at ${position}: need ${count}, have ${view.byteLength - position}`)
    }
  }

  const take = (count) => {
    require_bytes(count)
    const slice = bytes.subarray(position, position + count)
    position += count
    return slice
  }

  return {
    get position() {
      return position
    },
    set position(value) {
      position = value
    },
    get remaining() {
      return view.byteLength - position
    },
    get length() {
      return view.byteLength
    },
    get bytes() {
      return bytes
    },
    u8() {
      require_bytes(1)
      return view.getUint8(position++)
    },
    i8() {
      require_bytes(1)
      return view.getInt8(position++)
    },
    u16() {
      require_bytes(2)
      const value = view.getUint16(position, little)
      position += 2
      return value
    },
    i16() {
      require_bytes(2)
      const value = view.getInt16(position, little)
      position += 2
      return value
    },
    u32() {
      require_bytes(4)
      const value = view.getUint32(position, little)
      position += 4
      return value
    },
    i32() {
      require_bytes(4)
      const value = view.getInt32(position, little)
      position += 4
      return value
    },
    take,
    skip(count) {
      require_bytes(count)
      position += count
      return position
    },
    pad(count) {
      return this.skip(count)
    },
    align() {
      const pad = (4 - (position & 3)) & 3
      return this.skip(pad)
    },
    string8(declared) {
      return text.decode(take(declared))
    },
    string16() {
      const declared = this.u16()
      const value = text.decode(take(declared))
      this.align()
      return value
    },
    rest() {
      return take(view.byteLength - position)
    },
  }
}
