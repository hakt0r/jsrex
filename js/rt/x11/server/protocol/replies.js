// replies — typed reply builders shared by core and extension handlers.

import { finish_reply, reply_header, writer } from './writer.js'

/**
 * Build a reply whose payload is written by `body`.
 *
 * The header is 32 bytes. `data` is the second byte (usually 0; XFIXES and
 * RENDER use it for the major version).
 */
export const reply = (sequence, data, body = () => {}, { little = true } = {}) => {
  const w = writer({ little })
  const length_at = reply_header(w, data, sequence)
  body(w)
  return finish_reply(w, length_at)
}

export const empty_reply = (sequence, data = 0, little = true) =>
  reply(sequence, data, undefined, { little })

/** Integers in replies are padded to 4-byte boundaries automatically. */
export const reply_with = (sequence, data, values, little) => {
  const w = writer({ little })
  const length_at = reply_header(w, data, sequence)
  for (const value of values) w.u32(value)
  return finish_reply(w, length_at)
}
