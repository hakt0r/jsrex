// Extension registry table: wire name, version, allocated event/error codes.

export const EXTENSIONS = Object.freeze([
  Object.freeze({ name: 'BIG-REQUESTS', version: [0, 0], events: 0, errors: 0, firstEvent: 0, firstError: 0 }),
  Object.freeze({ name: 'XFIXES', version: [6, 0], events: 2, errors: 2, firstEvent: 87, firstError: 151 }),
  Object.freeze({ name: 'DAMAGE', version: [1, 1], events: 1, errors: 1, firstEvent: 91, firstError: 159 }),
  Object.freeze({ name: 'XInputExtension', version: [2, 4], events: 32, errors: 5, firstEvent: 65, firstError: 80 }),
  Object.freeze({ name: 'DRI3', version: [1, 4], events: 1, errors: 0, firstEvent: 92, firstError: 160 }),
  Object.freeze({ name: 'RENDER', version: [0, 11], events: 0, errors: 5, firstEvent: 0, firstError: 144 }),
  Object.freeze({ name: 'PRESENT', version: [1, 4], events: 3, errors: 0, firstEvent: 94, firstError: 162 }),
  Object.freeze({ name: 'SHAPE', version: [1, 1], events: 1, errors: 0, firstEvent: 64, firstError: 137 }),
  Object.freeze({ name: 'Composite', version: [0, 4], events: 0, errors: 0, firstEvent: 0, firstError: 0 }),
  Object.freeze({ name: 'RANDR', version: [1, 6], events: 2, errors: 5, firstEvent: 89, firstError: 147 }),
  Object.freeze({ name: 'MIT-SHM', version: [1, 2], events: 1, errors: 1, firstEvent: 97, firstError: 163 }),
  Object.freeze({ name: 'SYNC', version: [3, 1], events: 2, errors: 3, firstEvent: 83, firstError: 139 }),
  Object.freeze({ name: 'XKEYBOARD', version: [1, 0], events: 1, errors: 1, firstEvent: 93, firstError: 161 }),
  Object.freeze({ name: 'GLX', version: [1, 4], events: 0, errors: 0, firstEvent: 0, firstError: 0 }),
  Object.freeze({ name: 'XTEST', version: [2, 2], events: 0, errors: 0, firstEvent: 0, firstError: 0 }),
  Object.freeze({ name: 'XC-MISC', version: [1, 1], events: 0, errors: 0, firstEvent: 0, firstError: 0 }),
  Object.freeze({ name: 'Xinerama', version: [1, 1], events: 0, errors: 0, firstEvent: 0, firstError: 0 }),
  Object.freeze({ name: 'X-Resource', version: [1, 2], events: 0, errors: 0, firstEvent: 0, firstError: 0 }),
  Object.freeze({ name: 'XFree86-VidModeExtension', version: [2, 2], events: 0, errors: 7, firstEvent: 0, firstError: 164 }),
])

export const EXTENSION_BY_NAME = Object.freeze(
  EXTENSIONS.reduce((table, extension) => ({ ...table, [extension.name]: extension }), {}),
)
