// Xinerama 1.1 request opcodes.

export const XINERAMA = Object.freeze({
  QueryVersion: 0,
  GetState: 1,
  GetScreenCount: 2,
  GetScreenSize: 3,
  IsActive: 4,
  QueryScreens: 5,
})

export const XINERAMA_NAME = 'Xinerama'
export const XINERAMA_VERSION = Object.freeze({ major: 1, minor: 1 })
