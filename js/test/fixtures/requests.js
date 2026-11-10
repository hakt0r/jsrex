// Byte-exact core request fixtures. Length fields count 4-byte units,
// including the request header, per the X11 protocol.

export const REQUESTS = Object.freeze([
  Object.freeze({
    name: 'InternAtom',
    opcode: 16,
    hex: '10 00 04 00 07 00 00 00 57 4d 5f 4e 41 4d 45 00',
  }),
  Object.freeze({
    name: 'GetGeometry',
    opcode: 14,
    hex: '0e 00 02 00 00 01 00 00',
  }),
  Object.freeze({
    name: 'QueryExtension',
    opcode: 98,
    hex: '62 00 05 00 0c 00 00 00 42 49 47 2d 52 45 51 55 45 53 54 53',
  }),
  Object.freeze({
    name: 'MapWindow',
    opcode: 8,
    hex: '08 00 02 00 00 01 00 00',
  }),
  Object.freeze({
    name: 'GetProperty',
    opcode: 20,
    hex: '14 00 06 00 00 01 00 00 27 00 00 00 00 00 00 00 00 00 00 00 00 01 00 00',
  }),
])

export const REQUEST_HEX = Object.freeze(
  REQUESTS.reduce((table, request) => ({ ...table, [request.name]: request.hex }), {}),
)

export const REQUEST_OPCODE = Object.freeze(
  REQUESTS.reduce((table, request) => ({ ...table, [request.name]: request.opcode }), {}),
)
