// errors — X11 error packets. Handlers return these; they never throw.

import { ERROR } from './opcodes.js'
import { writer } from './writer.js'

/**
 * Build an error packet. `minor` is the extension minor opcode (0 for core),
 * `major` the request opcode.
 */
export const x_error = (code, sequence, value = 0, major = 0, minor = 0, little = true) => {
  const w = writer({ little })
  w.u8(0).u8(code).u16(sequence)
  w.u32(value)
  w.u16(minor)
  w.u8(major)
  w.pad(21)
  return w.finish()
}

export const bad_request = (sequence, major, minor = 0, little = true) =>
  x_error(ERROR.Request, sequence, 0, major, minor, little)
export const bad_value = (sequence, value, major, little = true) =>
  x_error(ERROR.Value, sequence, value, major, 0, little)
export const bad_window = (sequence, value, major, little = true) =>
  x_error(ERROR.Window, sequence, value, major, 0, little)
export const bad_pixmap = (sequence, value, major, little = true) =>
  x_error(ERROR.Pixmap, sequence, value, major, 0, little)
export const bad_atom = (sequence, value, major, little = true) =>
  x_error(ERROR.Atom, sequence, value, major, 0, little)
export const bad_cursor = (sequence, value, major, little = true) =>
  x_error(ERROR.Cursor, sequence, value, major, 0, little)
export const bad_font = (sequence, value, major, little = true) =>
  x_error(ERROR.Font, sequence, value, major, 0, little)
export const bad_drawable = (sequence, value, major, little = true) =>
  x_error(ERROR.Drawable, sequence, value, major, 0, little)
export const bad_gc = (sequence, value, major, little = true) =>
  x_error(ERROR.GContext, sequence, value, major, 0, little)
export const bad_colormap = (sequence, value, major, little = true) =>
  x_error(ERROR.Colormap, sequence, value, major, 0, little)
export const bad_match = (sequence, major, little = true) =>
  x_error(ERROR.Match, sequence, 0, major, 0, little)
export const bad_alloc = (sequence, major, little = true) =>
  x_error(ERROR.Alloc, sequence, 0, major, 0, little)
export const bad_length = (sequence, major, little = true) =>
  x_error(ERROR.Length, sequence, 0, major, 0, little)
export const bad_id_choice = (sequence, value, major, little = true) =>
  x_error(ERROR.IDChoice, sequence, value, major, 0, little)

export const extension_error = (sequence, extension, minor, value = 0, little = true) =>
  x_error(extension.firstError, sequence, value, extension.major, minor, little)
