// glyph decoding — 32-bit (subpixel) glyphs must keep their coverage.

import { test, assert } from 'test:runner'
import { read_glyphs } from 'rt:x11/server/pictures.js'

const reader = (bytes) => {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let offset = 0
  const read = (size, get) => () => {
    const value = get.call(view, offset, true)
    offset += size
    return value
  }
  return {
    u32: read(4, DataView.prototype.getUint32),
    u16: read(2, DataView.prototype.getUint16),
    i16: read(2, DataView.prototype.getInt16),
    take: (count) => {
      const slice = bytes.subarray(offset, offset + count)
      offset += count
      return slice
    },
  }
}

const words = (values) => {
  const bytes = new Uint8Array(values.length * 4)
  const view = new DataView(bytes.buffer)
  values.forEach((value, index) => view.setUint32(index * 4, value, true))
  return bytes
}

const glyph_body = (pixels) => {
  const header = new Uint8Array(12)
  const view = new DataView(header.buffer)
  view.setUint16(0, 2, true)
  view.setUint16(2, 2, true)
  view.setInt16(4, 0, true)
  view.setInt16(6, 2, true)
  view.setInt16(8, 2, true)
  view.setInt16(10, 0, true)
  const body = new Uint8Array([...header, ...pixels])
  return body
}

const decode = (format, pixels) => {
  const glyphset = { format, glyphs: new Map() }
  const bytes = new Uint8Array([...words([1, 42]), ...glyph_body(pixels)])
  assert.deepEqual(read_glyphs(glyphset, reader(bytes)), [42])
  return glyphset.glyphs.get(42)
}

await test('a depth-32 glyph aggregates all components as its coverage', () => {
  const pixels = [1, 2, 3, 0x10, 4, 5, 6, 0x80, 7, 8, 9, 0x00, 10, 11, 12, 0xff]
  const glyph = decode(4, pixels)
  assert.equal(glyph.depth, 32)
  assert.equal(glyph.stride, 4)
  assert.deepEqual([...glyph.bitmap], [0x10, 0x80, 0x00, 0x00, 0x09, 0xff, 0x00, 0x00])
})

await test('a depth-8 glyph keeps its bytes unchanged', () => {
  const pixels = [1, 2, 0, 0, 3, 4, 0, 0]
  const glyph = decode(6, pixels)
  assert.equal(glyph.depth, 8)
  assert.deepEqual([...glyph.bitmap], [1, 2, 0, 0, 3, 4, 0, 0])
})

await test('a batched multi-glyph request reads all infos before all bitmaps', () => {
  const info = (width, height) => {
    const header = new Uint8Array(12)
    const view = new DataView(header.buffer)
    view.setUint16(0, width, true)
    view.setUint16(2, height, true)
    view.setInt16(4, 0, true)
    view.setInt16(6, 2, true)
    view.setInt16(8, 2, true)
    view.setInt16(10, 0, true)
    return header
  }
  const first = [1, 2, 0, 0, 3, 4, 0, 0]
  const second = [5, 6, 0, 0, 7, 8, 0, 0]
  const glyphset = { format: 6, glyphs: new Map() }
  const bytes = new Uint8Array([
    ...words([2, 42, 43]),
    ...info(2, 2), ...info(2, 2),
    ...first, ...second,
  ])
  assert.deepEqual(read_glyphs(glyphset, reader(bytes)), [42, 43])
  assert.deepEqual([...glyphset.glyphs.get(42).bitmap], first)
  assert.deepEqual([...glyphset.glyphs.get(43).bitmap], second)
})
