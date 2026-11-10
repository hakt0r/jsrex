// Composite 0.4 minor opcodes and redirect modes.

export const COMPOSITE = Object.freeze({
  QueryVersion: 0,
  RedirectWindow: 1,
  RedirectSubwindows: 2,
  UnredirectWindow: 3,
  UnredirectSubwindows: 4,
  CreateRegionFromBorderClip: 5,
  NameWindowPixmap: 6,
  GetOverlayWindow: 7,
  ReleaseOverlayWindow: 8,
})

export const COMPOSITE_REDIRECT = Object.freeze({
  Automatic: 0,
  Manual: 1,
})

export const COMPOSITE_NAME = 'Composite'
export const COMPOSITE_VERSION = Object.freeze({ major: 0, minor: 4 })
