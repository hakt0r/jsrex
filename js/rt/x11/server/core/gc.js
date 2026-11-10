// core/gc — graphics-context value parsing shared by CreateGC and ChangeGC.

import { GC } from '../protocol/opcodes.js'

const byte = (slot) => slot & 0xff
const word = (slot) => slot & 0xffff
const short = (slot) => (slot << 16) >> 16
const flag = (slot) => (slot & 0xff) !== 0

export const GC_FIELDS = [
  { bit: GC.Function, key: 'function', extract: byte },
  { bit: GC.PlaneMask, key: 'planeMask', extract: (v) => v >>> 0 },
  { bit: GC.Foreground, key: 'foreground', extract: (v) => v >>> 0 },
  { bit: GC.Background, key: 'background', extract: (v) => v >>> 0 },
  { bit: GC.LineWidth, key: 'lineWidth', extract: word },
  { bit: GC.LineStyle, key: 'lineStyle', extract: byte },
  { bit: GC.CapStyle, key: 'capStyle', extract: byte },
  { bit: GC.JoinStyle, key: 'joinStyle', extract: byte },
  { bit: GC.FillStyle, key: 'fillStyle', extract: byte },
  { bit: GC.FillRule, key: 'fillRule', extract: byte },
  { bit: GC.Tile, key: 'tile', extract: (v) => v >>> 0 },
  { bit: GC.Stipple, key: 'stipple', extract: (v) => v >>> 0 },
  { bit: GC.TileStippleXOrigin, key: 'tileStippleXOrigin', extract: short },
  { bit: GC.TileStippleYOrigin, key: 'tileStippleYOrigin', extract: short },
  { bit: GC.Font, key: 'font', extract: (v) => v >>> 0 },
  { bit: GC.SubwindowMode, key: 'subwindowMode', extract: byte },
  { bit: GC.GraphicsExposures, key: 'graphicsExposures', extract: flag },
  { bit: GC.ClipXOrigin, key: 'clipXOrigin', extract: short },
  { bit: GC.ClipYOrigin, key: 'clipYOrigin', extract: short },
  { bit: GC.ClipMask, key: 'clipMask', extract: (v) => v >>> 0 },
  { bit: GC.DashOffset, key: 'dashOffset', extract: word },
  { bit: GC.DashList, key: 'dashes', extract: null },
  { bit: GC.ArcMode, key: 'arcMode', extract: byte },
]

export const DEFAULT_GC_VALUES = Object.freeze({
  function: 3,
  planeMask: 0xffffffff,
  foreground: 0,
  background: 1,
  lineWidth: 0,
  lineStyle: 0,
  capStyle: 1,
  joinStyle: 0,
  fillStyle: 0,
  fillRule: 0,
  tile: 0,
  stipple: 0,
  tileStippleXOrigin: 0,
  tileStippleYOrigin: 0,
  font: 0,
  subwindowMode: 0,
  graphicsExposures: true,
  clipXOrigin: 0,
  clipYOrigin: 0,
  clipMask: 0,
  dashOffset: 0,
  dashes: [],
  arcMode: 0,
})

/** Read a GC value list. All standard fields occupy one CARD32 slot. */
export const read_gc_values = (r, mask) => {
  const values = {}
  for (const field of GC_FIELDS) {
    if ((mask & field.bit) === 0) continue
    if (field.extract === null) {
      const count = r.u8()
      values.dashes = Array.from(r.take(count))
      r.align()
      continue
    }
    values[field.key] = field.extract(r.u32())
  }
  return values
}

export const copy_gc_values = (source, mask) => {
  const values = {}
  for (const field of GC_FIELDS) {
    if ((mask & field.bit) !== 0) values[field.key] = source[field.key]
  }
  return values
}
