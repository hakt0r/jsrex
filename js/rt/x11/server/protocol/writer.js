// writer — growable and fixed-size little/big-endian packet builders.

const encoder = new TextEncoder()
const INITIAL = 256

const grow = (state, count) => {
  let next = state.buffer.length * 2
  while (next < state.position + count) next *= 2
  const grown = new Uint8Array(next)
  grown.set(state.buffer.subarray(0, state.position))
  state.buffer = grown
  state.view = new DataView(grown.buffer)
}

const overflow = () => {
  throw new RangeError('fixed writer overflow')
}

const create = (size, little, ensure_more) => {
  const state = { buffer: new Uint8Array(size), view: null, position: 0 }
  state.view = new DataView(state.buffer.buffer)

  const ensure = (count) => {
    if (state.position + count <= state.buffer.length) return
    ensure_more(state, count)
  }

  const api = {
    get length() {
      return state.position
    },
    set length(value) {
      state.position = value
    },
    get little() {
      return little
    },
    reset() {
      state.position = 0
      return api
    },
    u8(value) {
      ensure(1)
      state.view.setUint8(state.position, value & 0xff)
      state.position += 1
      return api
    },
    i8(value) {
      ensure(1)
      state.view.setInt8(state.position, value)
      state.position += 1
      return api
    },
    u16(value) {
      ensure(2)
      state.view.setUint16(state.position, value & 0xffff, little)
      state.position += 2
      return api
    },
    i16(value) {
      ensure(2)
      state.view.setInt16(state.position, value, little)
      state.position += 2
      return api
    },
    u32(value) {
      ensure(4)
      state.view.setUint32(state.position, value >>> 0, little)
      state.position += 4
      return api
    },
    i32(value) {
      ensure(4)
      state.view.setInt32(state.position, value | 0, little)
      state.position += 4
      return api
    },
    bytes(data) {
      ensure(data.length)
      state.buffer.set(data, state.position)
      state.position += data.length
      return api
    },
    string8(value) {
      return api.bytes(encoder.encode(value))
    },
    pad(count = 1) {
      ensure(count)
      state.buffer.fill(0, state.position, state.position + count)
      state.position += count
      return api
    },
    align() {
      const pad = (4 - (state.position & 3)) & 3
      for (let index = 0; index < pad; index++) api.u8(0)
    },
    patch_u16(offset, value) {
      state.view.setUint16(offset, value & 0xffff, little)
      return api
    },
    patch_u32(offset, value) {
      state.view.setUint32(offset, value >>> 0, little)
      return api
    },
    at(offset) {
      return state.view.getUint8(offset)
    },
    finish() {
      return state.buffer.slice(0, state.position)
    },
  }

  return api
}

/**
 * Create a writer. `little` follows the connection's byte order so replies and
 * events match what the client asked for during setup.
 */
export const writer = ({ little = true, size = INITIAL } = {}) => create(size, little, grow)

/**
 * A writer over one buffer of known size, reused for every packet of a kind.
 * Nothing is allocated per packet; callers finish() a copy only when they emit.
 * Fixed writers exist for hot event paths where a growable writer's buffer,
 * DataView and closures would otherwise be garbage on every event.
 */
export const fixed_writer = ({ little = true, size = 64 } = {}) => create(size, little, overflow)

/** A request header is 4 bytes: opcode, data, length-in-words. */
export const request_header = (w, opcode, data = 0) => {
  w.u8(opcode)
  w.u8(data)
  const length_at = w.length
  w.u16(0)
  return length_at
}

/** Patch a request's length field once its body is written. X11 counts the
 * 4-byte header in the length, so the value is the whole request in words. */
export const finish_request = (w, length_at) => {
  w.patch_u16(length_at, w.length / 4)
  return w.finish()
}

/** A reply header is 8 bytes: type, data, sequence, length. The remaining 24
 * bytes of the slot belong to the reply body, so callers write their fields
 * from here and finish_reply pads the slot to 32 bytes. */
export const reply_header = (w, data = 0, sequence = 0) => {
  w.u8(1).u8(data).u16(sequence)
  const length_at = w.length
  w.u32(0)
  return length_at
}

export const finish_reply = (w, length_at) => {
  w.align()
  while (w.length < 32) w.pad(1)
  w.patch_u32(length_at, w.length / 4 - 8)
  return w.finish()
}

/** A core event header is 32 bytes; `detail` occupies the second byte. */
export const event_header = (w, code, detail = 0, sequence = 0) => {
  w.u8(code).u8(detail).u16(sequence).u32(0)
  return w
}

export const finish_event = (w) => {
  while (w.length < 32) w.pad(1)
  return w.finish()
}
