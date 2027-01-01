import { rect, intersect, intersect_rect } from 'rt:x11/server/regions.js'
import { bitmap_of, is_bitmap } from 'rt:x11/server/bitmap.js'

const clip_origin = (picture) => ({
  x: picture.values.clipXOrigin ?? 0,
  y: picture.values.clipYOrigin ?? 0,
})
const limited = (pieces, box) => {
  const kept = box === null || box === undefined
    ? pieces
    : pieces.map((piece) => intersect_rect(piece, box)).filter((piece) => piece !== null)
  return kept.length === 0 ? null : kept
}
const region_clip = (picture, box) => {
  const region = picture.values.clip
  if (region === undefined || region === null) return undefined
  const origin = clip_origin(picture)
  const pieces = region.rectangles.map((source) =>
    rect(source.x + origin.x, source.y + origin.y, source.width, source.height))
  return limited(pieces, box)
}
const mask_record = (state, id) => {
  const record = state.resources.get(id)
  if (record === undefined || record === null) return null
  if (record.type === 'pixmap') return record
  return record.type === 'picture' ? state.resources.get(record.drawable) ?? null : null
}

// The mask is sampled at request time, while the fill that drew it may still be
// queued for the renderer; the bitmap shadow is the only synchronous copy.
const mask_source = (record) => {
  if (!is_bitmap(record)) return null
  const bits = bitmap_of(record)
  return bits === null ? null : { width: record.width, height: record.height, pixels: bits }
}
const covered = (source, x, y) => source.pixels[y * source.width + x] !== 0
const push_run = (runs, origin, y, start, end) => {
  if (start !== null) runs.push(rect(origin.x + start, origin.y + y, end - start, 1))
}
const scan_row = (source, origin, y, left, right, runs) => {
  let start = null
  for (let x = left; x < right; x++) {
    if (covered(source, x, y)) {
      if (start === null) start = x
      continue
    }
    push_run(runs, origin, y, start, x)
    start = null
  }
  push_run(runs, origin, y, start, right)
}
const mask_runs = (source, origin, box) => {
  const area = box ?? rect(origin.x, origin.y, source.width, source.height)
  const left = Math.max(0, area.x - origin.x)
  const top = Math.max(0, area.y - origin.y)
  const right = Math.min(source.width, area.x + area.width - origin.x)
  const bottom = Math.min(source.height, area.y + area.height - origin.y)
  const runs = []
  for (let y = top; y < bottom; y++) scan_row(source, origin, y, left, right, runs)
  return runs
}

// A mask we cannot read synchronously is not the same as an empty mask: hiding
// a client's whole surface because our shadow is missing is never the right
// answer, so an unknown mask means "no clip" (draw it, do not drop it).
const mask_clip = (state, picture, box) => {
  const id = picture.values.clipMask ?? 0
  if (id === 0) return undefined
  const record = mask_record(state, id)
  if (record === null) return undefined
  const source = mask_source(record)
  if (source === null) return undefined
  const runs = mask_runs(source, clip_origin(picture), box)
  return runs.length === 0 ? null : runs
}

// A picture has one client clip: the last SetPictureClipRectangles or
// ChangePicture(CPClipMask) wins, and None clears it (RENDER §14).
const combine = (region, mask) => {
  if (region === undefined) return mask
  if (mask === undefined) return region
  if (region === null || mask === null) return null
  const pieces = intersect(region, mask)
  return pieces.length === 0 ? null : pieces
}
export const clip_of = (state, picture, box) => combine(region_clip(picture, box), mask_clip(state, picture, box))
