// Connection-setup fixtures: little/big endian requests and a success prefix.

import { hex_to_bytes } from './bytes.js'

export const SETUP_REQUEST = Uint8Array.from([
  0x6c, 0x00,
  0x0b, 0x00,
  0x00, 0x00,
  0x00, 0x00,
  0x00, 0x00,
  0x00, 0x00,
])

export const SETUP_REQUEST_BIG = Uint8Array.from([
  0x42, 0x00,
  0x00, 0x0b,
  0x00, 0x00,
  0x00, 0x00,
  0x00, 0x00,
  0x00, 0x00,
])

export const SETUP_REQUEST_HEX = '6c 00 0b 00 00 00 00 00 00 00 00 00'
export const SETUP_REQUEST_BIG_HEX = '42 00 00 0b 00 00 00 00 00 00 00 00'

export const ID_BASE = 0x200000
export const ID_MASK = 0x1fffff

export const SETUP_SUCCESS_PREFIX_HEX =
  '01 00 0b 00 00 00 1d 00 88 a5 b8 00 00 00 20 00 ff ff 1f 00 ' +
  '00 01 00 00 07 00 64 6f 6d 69 6e 75 78 00 ff ff 01 01 00 00'

export const SETUP_SUCCESS_PREFIX = hex_to_bytes(SETUP_SUCCESS_PREFIX_HEX)
