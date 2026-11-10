// bitmap — a CPU shadow for depth-1 pixmaps, so a clip mask can become clip
// rectangles even when the renderer keeps its only copy on the GPU.

export const is_bitmap = (record) =>
  record !== null && record !== undefined && record.type === 'pixmap' && record.depth === 1

export const bitmap_of = (record) => {
  if (!is_bitmap(record)) return null
  const size = record.width * record.height
  if (!(record.bitmap instanceof Uint8Array) || record.bitmap.length !== size) record.bitmap = new Uint8Array(size)
  return record.bitmap
}

const areas_of = (rect, clip) =>
  clip === undefined || clip === null ? [rect] : Array.isArray(clip) ? clip : [clip]

const span_of = (record, rect, area) => ({
  left: Math.max(0, rect.x, area.x),
  top: Math.max(0, rect.y, area.y),
  right: Math.min(record.width, rect.x + rect.width, area.x + area.width),
  bottom: Math.min(record.height, rect.y + rect.height, area.y + area.height),
})

export const bitmap_fill = (record, rect, on, clip) => {
  const bits = bitmap_of(record)
  if (bits === null) return
  for (const area of areas_of(rect, clip)) {
    const span = span_of(record, rect, area)
    for (let y = span.top; y < span.bottom; y++) {
      bits.fill(on ? 1 : 0, y * record.width + span.left, y * record.width + span.right)
    }
  }
}

const copy_one = (bits, from, record, source, point) => {
  if (point.sx < 0 || point.sx >= source.width || point.sy < 0 || point.sy >= source.height) return
  if (point.dx < 0 || point.dx >= record.width || point.dy < 0 || point.dy >= record.height) return
  bits[point.dy * record.width + point.dx] = from[point.sy * source.width + point.sx]
}

export const bitmap_copy = (record, source, srcRect, dstRect) => {
  const bits = bitmap_of(record)
  const from = bitmap_of(source)
  if (bits === null || from === null) return
  const width = Math.min(srcRect.width, dstRect.width)
  const height = Math.min(srcRect.height, dstRect.height)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      copy_one(bits, from, record, source, {
        sx: srcRect.x + x, sy: srcRect.y + y, dx: dstRect.x + x, dy: dstRect.y + y,
      })
    }
  }
}
