// MIT-SHM pixel packing and bit conversion helpers.
import { bitmap_of } from 'rt:x11/server/bitmap.js'

export const BPP = 4
export const XYBITMAP = 1

export const bitmap_line = (width) => Math.ceil(width / 32) * 4
const bit_set = (row, x) => (row[x >> 3] & (0x80 >> (x & 7))) !== 0

export const shade_bits = (record, source, request) => {
  const bits = bitmap_of(record)
  if (bits === null) return
  for (let row = 0; row < request.height; row++) {
    const line = source.subarray(row * request.stride)
    for (let column = 0; column < request.width; column++) {
      const x = request.x + column, y = request.y + row
      if (x < 0 || x >= record.width || y < 0 || y >= record.height) continue
      bits[y * record.width + x] = bit_set(line, (request.bitOffset ?? 0) + column) ? 1 : 0
    }
  }
}

export const unpack_bits = (source, request) => {
  const out = new Uint8Array(request.width * request.height * BPP)
  for (let row = 0; row < request.height; row++) {
    const line = source.subarray(row * request.stride)
    for (let column = 0; column < request.width; column++) {
      if (!bit_set(line, (request.bitOffset ?? 0) + column)) continue
      out.fill(0xff, (row * request.width + column) * BPP, (row * request.width + column + 1) * BPP)
    }
  }
  return out
}


const pack_bits = (pixels, width, height, planeMask) => {
  const stride = Math.ceil(width / 32) * 4
  const out = new Uint8Array(stride * height)
  const view = new DataView(pixels.buffer, pixels.byteOffset, pixels.byteLength)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const value = view.getUint32((y * width + x) * BPP, true)
      if ((value & planeMask) !== 0) out[y * stride + (x >> 3)] |= 0x80 >> (x & 7)
    }
  }
  return out
}
const mask_pixels = (pixels, width, height, planeMask, depth) => {
  const keep = depth === 32 ? 0xffffffff : 0x00ffffff
  const out = new Uint8Array(width * height * BPP)
  const view = new DataView(out.buffer)
  for (let index = 0; index < width * height; index++) {
    const at = index * BPP
    const value = (pixels[at] | (pixels[at + 1] << 8) | (pixels[at + 2] << 16) | (pixels[at + 3] << 24)) >>> 0
    view.setUint32(at, (value & planeMask & keep) >>> 0, true)
  }
  return out
}
export const encode = (pixels, width, height, format, planeMask, depth) =>
  format === XYBITMAP ? pack_bits(pixels, width, height, planeMask) : mask_pixels(pixels, width, height, planeMask, depth)

export const abandon = (release, value) => (release(), value)
export const empty_pixels = (request) => new Uint8Array(request.width * request.height * BPP)

const intersect = (left, right) => {
  const x = Math.max(left.x, right.x)
  const y = Math.max(left.y, right.y)
  const rightEdge = Math.min(left.x + left.width, right.x + right.width)
  const bottom = Math.min(left.y + left.height, right.y + right.height)
  return rightEdge > x && bottom > y ? { x, y, width: rightEdge - x, height: bottom - y } : null
}

export const clipped_regions = (target, gc, box) => {
  const values = gc?.values ?? {}
  const bounds = { x: 0, y: 0, width: target.width, height: target.height }
  const clips = values.clipRectangles === undefined
    ? [bounds]
    : values.clipRectangles.map((entry) => ({
      x: entry.x + (values.clipXOrigin ?? 0), y: entry.y + (values.clipYOrigin ?? 0),
      width: entry.width, height: entry.height,
    }))
  return clips.map((entry) => intersect(intersect(box, entry), bounds)).filter((entry) => entry !== null)
}

export const union_box = (boxes) => boxes.reduce((union, box) => {
  if (union === null) return { ...box }
  const right = Math.max(union.x + union.width, box.x + box.width)
  const bottom = Math.max(union.y + union.height, box.y + box.height)
  return {
    x: Math.min(union.x, box.x), y: Math.min(union.y, box.y),
    width: right - Math.min(union.x, box.x), height: bottom - Math.min(union.y, box.y),
  }
}, null)
