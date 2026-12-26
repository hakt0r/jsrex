// RANDR 1.6 minor opcodes, notify masks, rotations and connection states.

import { EXTENSION_BY_NAME } from './extensions.js'

const RANDR_FIRST_ERROR = EXTENSION_BY_NAME.RANDR.firstError

export const RANDR = Object.freeze({
  QueryVersion: 0,
  OldGetScreenInfo: 1,
  SetScreenConfig: 2,
  OldScreenChangeSelectInput: 3,
  SelectInput: 4,
  GetScreenInfo: 5,
  GetScreenSizeRange: 6,
  SetScreenSize: 7,
  GetScreenResources: 8,
  GetOutputInfo: 9,
  ListOutputProperties: 10,
  QueryOutputProperty: 11,
  ConfigureOutputProperty: 12,
  ChangeOutputProperty: 13,
  DeleteOutputProperty: 14,
  GetOutputProperty: 15,
  CreateMode: 16,
  DestroyMode: 17,
  AddOutputMode: 18,
  DeleteOutputMode: 19,
  GetCrtcInfo: 20,
  SetCrtcConfig: 21,
  GetCrtcGammaSize: 22,
  GetCrtcGamma: 23,
  SetCrtcGamma: 24,
  GetScreenResourcesCurrent: 25,
  SetCrtcTransform: 26,
  GetCrtcTransform: 27,
  GetPanning: 28,
  SetPanning: 29,
  SetOutputPrimary: 30,
  GetOutputPrimary: 31,
  GetProviders: 32,
  GetProviderInfo: 33,
  SetProviderOffloadSink: 34,
  SetProviderOutputSource: 35,
  ListProviderProperties: 36,
  QueryProviderProperty: 37,
  ConfigureProviderProperty: 38,
  ChangeProviderProperty: 39,
  DeleteProviderProperty: 40,
  GetProviderProperty: 41,
  GetMonitors: 42,
  SetMonitor: 43,
  DeleteMonitor: 44,
  CreateLease: 45,
  FreeLease: 46,
})

// Extension errors reach the wire as firstError + code; ctx.error writes the code verbatim.
export const RANDR_ERROR = Object.freeze({
  BadRROutput: RANDR_FIRST_ERROR,
  BadRRCrtc: RANDR_FIRST_ERROR + 1,
  BadRRMode: RANDR_FIRST_ERROR + 2,
  BadRRProvider: RANDR_FIRST_ERROR + 3,
  BadRRLease: RANDR_FIRST_ERROR + 4,
})

export const RANDR_EVENT = Object.freeze({
  ScreenChangeNotify: 0,
  Notify: 1,
})

export const RANDR_NOTIFY_MASK = Object.freeze({
  ScreenChange: 1 << 0,
  CrtcChange: 1 << 1,
  OutputChange: 1 << 2,
  OutputProperty: 1 << 3,
  ProviderChange: 1 << 4,
  ProviderProperty: 1 << 5,
  ResourceChange: 1 << 6,
  Lease: 1 << 7,
})

export const RANDR_NOTIFY = Object.freeze({
  CrtcChange: 0,
  OutputChange: 1,
  OutputProperty: 2,
  ProviderChange: 3,
  ProviderProperty: 4,
  ResourceChange: 5,
  Lease: 6,
})

export const RANDR_ROTATION = Object.freeze({
  Rotate0: 1,
  Rotate90: 2,
  Rotate180: 4,
  Rotate270: 8,
  ReflectX: 16,
  ReflectY: 32,
})

export const RANDR_CONNECTION = Object.freeze({
  Connected: 0,
  Disconnected: 1,
  Unknown: 2,
})

export const RANDR_SET_CONFIG = Object.freeze({
  Success: 0,
  InvalidConfigTime: 1,
  InvalidTime: 2,
  Failed: 3,
})

export const RANDR_TRANSFORM = Object.freeze({
  Unit: 1 << 0,
  ScaleUp: 1 << 1,
  ScaleDown: 1 << 2,
  Projective: 1 << 3,
})

export const RANDR_CAPABILITY = Object.freeze({
  None: 0,
  SourceOutput: 1,
  SinkOutput: 2,
  SourceOffload: 4,
  SinkOffload: 8,
})
