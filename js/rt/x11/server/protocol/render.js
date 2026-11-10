// RENDER 0.11 minor opcodes, picture attributes and PictOp operators.

import { EXTENSION_BY_NAME } from './extensions.js'

const RENDER_FIRST_ERROR = EXTENSION_BY_NAME.RENDER.firstError

export const RENDER = Object.freeze({
  QueryVersion: 0,
  QueryPictFormats: 1,
  QueryPictIndexValues: 2,
  QueryDithers: 3,
  CreatePicture: 4,
  ChangePicture: 5,
  SetPictureClipRectangles: 6,
  FreePicture: 7,
  Composite: 8,
  Scale: 9,
  Trapezoids: 10,
  Triangles: 11,
  TriStrip: 12,
  TriFan: 13,
  ColorTrapezoids: 14,
  ColorTriangles: 15,
  CreateGlyphSet: 17,
  ReferenceGlyphSet: 18,
  FreeGlyphSet: 19,
  AddGlyphs: 20,
  AddGlyphsFromPicture: 21,
  FreeGlyphs: 22,
  CompositeGlyphs8: 23,
  CompositeGlyphs16: 24,
  CompositeGlyphs32: 25,
  FillRectangles: 26,
  CreateCursor: 27,
  SetPictureTransform: 28,
  QueryFilters: 29,
  SetPictureFilter: 30,
  CreateAnimCursor: 31,
  AddTraps: 32,
  CreateSolidFill: 33,
  CreateLinearGradient: 34,
  CreateRadialGradient: 35,
  CreateConicalGradient: 36,
})

// Extension errors reach the wire as firstError + code; ctx.error writes the code verbatim.
export const RENDER_ERROR = Object.freeze({
  BadPictFormat: RENDER_FIRST_ERROR,
  BadPicture: RENDER_FIRST_ERROR + 1,
  BadPictOp: RENDER_FIRST_ERROR + 2,
  BadGlyphSet: RENDER_FIRST_ERROR + 3,
  BadGlyph: RENDER_FIRST_ERROR + 4,
})

export const RENDER_PICT_TYPE = Object.freeze({
  Indexed: 0,
  Direct: 1,
})

export const PICT_OP = Object.freeze({
  Clear: 0,
  Src: 1,
  Dst: 2,
  Over: 3,
  OverReverse: 4,
  In: 5,
  InReverse: 6,
  Out: 7,
  OutReverse: 8,
  Atop: 9,
  AtopReverse: 10,
  Xor: 11,
  Add: 12,
  Saturate: 13,
  Multiply: 0x30,
  Screen: 0x31,
  Overlay: 0x32,
  Darken: 0x33,
  Lighten: 0x34,
  ColorDodge: 0x35,
  ColorBurn: 0x36,
  HardLight: 0x37,
  SoftLight: 0x38,
  Difference: 0x39,
  Exclusion: 0x3a,
  HSLHue: 0x3b,
  HSLSaturation: 0x3c,
  HSLColor: 0x3d,
  HSLLuminosity: 0x3e,
})

export const CP = Object.freeze({
  Repeat: 1 << 0,
  AlphaMap: 1 << 1,
  AlphaXOrigin: 1 << 2,
  AlphaYOrigin: 1 << 3,
  ClipXOrigin: 1 << 4,
  ClipYOrigin: 1 << 5,
  ClipMask: 1 << 6,
  GraphicsExposure: 1 << 7,
  SubwindowMode: 1 << 8,
  PolyEdge: 1 << 9,
  PolyMode: 1 << 10,
  Dither: 1 << 11,
  ComponentAlpha: 1 << 12,
})

export const REPEAT = Object.freeze({
  None: 0,
  Normal: 1,
  Pad: 2,
  Reflect: 3,
})

export const POLY_EDGE = Object.freeze({
  Sharp: 0,
  Smooth: 1,
})

export const POLY_MODE = Object.freeze({
  Precise: 0,
  Imprecise: 1,
})

export const SUBPIXEL = Object.freeze({
  Unknown: 0,
  HorizontalRGB: 1,
  HorizontalBGR: 2,
  VerticalRGB: 3,
  VerticalBGR: 4,
  None: 5,
})

export const FILTER = Object.freeze({
  Nearest: 'nearest',
  Bilinear: 'bilinear',
  Convolution: 'convolution',
  Fast: 'fast',
  Good: 'good',
  Best: 'best',
})

export const RENDER_FORMATS = Object.freeze([
  'A1',
  'A4',
  'A8',
  'RGB8',
  'RGB16',
  'RGB24',
  'RGB32',
  'ARGB32',
  'XRGB32',
  'BGR8',
  'BGR16',
  'BGR24',
  'ABGR32',
  'XBGR32',
])
