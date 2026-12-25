// XFree86-VidModeExtension 2.2 minor opcodes, errors and permissions.

export const VIDMODE_NAME = 'XFree86-VidModeExtension'

export const VIDMODE_VERSION = Object.freeze([2, 2])

export const VIDMODE = Object.freeze({
  QueryVersion: 0,
  GetModeLine: 1,
  ModModeLine: 2,
  SwitchMode: 3,
  GetMonitor: 4,
  LockModeSwitch: 5,
  GetAllModeLines: 6,
  AddModeLine: 7,
  DeleteModeLine: 8,
  ValidateModeLine: 9,
  SwitchToMode: 10,
  GetViewPort: 11,
  SetViewPort: 12,
  GetDotClocks: 13,
  SetClientVersion: 14,
  SetGamma: 15,
  GetGamma: 16,
  GetGammaRamp: 17,
  SetGammaRamp: 18,
  GetGammaRampSize: 19,
  GetPermissions: 20,
})

export const VIDMODE_ERROR = Object.freeze({
  BadClock: 0,
  BadHTimings: 1,
  BadVTimings: 2,
  ModeUnsuitable: 3,
  ExtensionDisabled: 4,
  ClientNotLocal: 5,
  ZoomLocked: 6,
})

export const VIDMODE_PERMISSION = Object.freeze({
  Read: 1,
  Write: 2,
})
