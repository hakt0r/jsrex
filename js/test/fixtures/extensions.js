// QueryExtension and per-extension QueryVersion request fixtures.
// The first byte of every version request is a placeholder major opcode,
// because the server assigns extension majors at QueryExtension time.

export const MAJOR_PLACEHOLDER = 0x80

export const EXTENSION_QUERY = Object.freeze([
  Object.freeze({ name: 'BIG-REQUESTS', query: '62 00 05 00 0c 00 00 00 42 49 47 2d 52 45 51 55 45 53 54 53', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'XFIXES', query: '62 00 04 00 06 00 00 00 58 46 49 58 45 53 00 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'DAMAGE', query: '62 00 04 00 06 00 00 00 44 41 4d 41 47 45 00 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'XInputExtension', query: '62 00 06 00 0f 00 00 00 58 49 6e 70 75 74 45 78 74 65 6e 73 69 6f 6e 00', minor: 47, version: '80 2f 02 00 02 00 02 00' }),
  Object.freeze({ name: 'DRI3', query: '62 00 03 00 04 00 00 00 44 52 49 33', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'RENDER', query: '62 00 04 00 06 00 00 00 52 45 4e 44 45 52 00 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'PRESENT', query: '62 00 04 00 07 00 00 00 50 52 45 53 45 4e 54 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'SHAPE', query: '62 00 04 00 05 00 00 00 53 48 41 50 45 00 00 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'Composite', query: '62 00 05 00 09 00 00 00 43 6f 6d 70 6f 73 69 74 65 00 00 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'RANDR', query: '62 00 04 00 05 00 00 00 52 41 4e 44 52 00 00 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'MIT-SHM', query: '62 00 04 00 07 00 00 00 4d 49 54 2d 53 48 4d 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'SYNC', query: '62 00 03 00 04 00 00 00 53 59 4e 43', minor: 0, version: '80 00 02 00 03 00 01 00' }),
  Object.freeze({ name: 'XKEYBOARD', query: '62 00 05 00 09 00 00 00 58 4b 45 59 42 4f 41 52 44 00 00 00', minor: 0, version: '80 00 02 00 01 00 00 00' }),
  Object.freeze({ name: 'GLX', query: '62 00 03 00 03 00 00 00 47 4c 58 00', minor: 7, version: '80 07 03 00 01 00 00 00 04 00 00 00' }),
  Object.freeze({ name: 'XTEST', query: '62 00 04 00 05 00 00 00 58 54 45 53 54 00 00 00', minor: 0, version: '80 00 02 00 02 00 02 00' }),
  Object.freeze({ name: 'XC-MISC', query: '62 00 04 00 07 00 00 00 58 43 2d 4d 49 53 43 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'Xinerama', query: '62 00 04 00 08 00 00 00 58 69 6e 65 72 61 6d 61', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'X-Resource', query: '62 00 05 00 0a 00 00 00 58 2d 52 65 73 6f 75 72 63 65 00 00', minor: 0, version: '80 00 01 00' }),
  Object.freeze({ name: 'XFree86-VidModeExtension', query: '62 00 08 00 18 00 00 00 58 46 72 65 65 38 36 2d 56 69 64 4d 6f 64 65 45 78 74 65 6e 73 69 6f 6e', minor: 0, version: '80 00 01 00' }),
])
