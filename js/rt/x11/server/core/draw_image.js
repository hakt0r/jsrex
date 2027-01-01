import { bitmap_of } from '../bitmap.js'

export const to_bgra = (data, spec, little, depth, crop = null) => {
  const { width, height, leftPad } = spec
  const rowBytes = width * 4 + (leftPad >> 3)
  if (data.length < rowBytes * height) return null
  const originX = crop?.x ?? 0, originY = crop?.y ?? 0
  const cropWidth = crop?.width ?? width, cropHeight = crop?.height ?? height
  const out = new Uint8Array(cropWidth * cropHeight * 4)
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength)
  for (let y = 0; y < cropHeight; y++) {
    for (let x = 0; x < cropWidth; x++) {
      const value = view.getUint32((originY + y) * rowBytes + (leftPad >> 3) + (originX + x) * 4, little)
      const dst = (y * cropWidth + x) * 4
      out[dst] = value & 0xff
      out[dst + 1] = (value >>> 8) & 0xff
      out[dst + 2] = (value >>> 16) & 0xff
      out[dst + 3] = depth === 32 ? (value >>> 24) & 0xff : 0xff
    }
  }
  return out
}
const bit_at = (data, rowBytes, row, bit) =>
  (data[row * rowBytes + (bit >> 3)] & (1 << (bit & 7))) !== 0
const each_bit = (data, layout, box, origin, visit) => {
  for (let row = 0; row < box.height; row++) {
    for (let column = 0; column < box.width; column++) {
      const bit = bit_at(data, layout.rowBytes, origin.y + row, layout.bitOffset + origin.x + column)
      visit(row, column, bit)
    }
  }
}
export const bits_for_box = (data, layout, box, origin) => {
  const out = new Uint8Array(box.width * box.height * 4)
  each_bit(data, layout, box, origin, (row, column, bit) => {
    if (bit) out.fill(0xff, (row * box.width + column) * 4, (row * box.width + column + 1) * 4)
  })
  return out
}
export const shade_bitmap = (drawable, data, layout, box, origin) => {
  const bits = bitmap_of(drawable)
  if (bits === null) return
  each_bit(data, layout, box, origin, (row, column, bit) => {
    bits[(box.y + row) * drawable.width + box.x + column] = bit ? 1 : 0
  })
}
export const pixel_bytes = (pixel, depth) => {
  const value = (pixel ?? 0) >>> 0
  return [value & 0xff, (value >>> 8) & 0xff, (value >>> 16) & 0xff, depth === 32 ? (value >>> 24) & 0xff : 0xff]
}
export const expanded_bits = (data, layout, box, origin, fg, bg) => {
  const out = new Uint8Array(box.width * box.height * 4)
  each_bit(data, layout, box, origin, (row, column, bit) => {
    out.set(bit ? fg : bg, (row * box.width + column) * 4)
  })
  return out
}
export const upload_box = (renderer, image, box, bytes) =>
  renderer.queue({ kind: 'upload', image, x: box.x, y: box.y, width: box.width, height: box.height, stride: box.width * 4, bytes })
