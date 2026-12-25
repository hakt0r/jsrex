import { REPEAT } from 'rt:x11/server/protocol/render.js'
import { intersect_rect } from 'rt:x11/server/regions.js'

const FULL = 0xff
const MAX_TILES = 4096

const render_of = (state) => state.hooks.render

export const axis_transform = (picture) => {
  const matrix = picture?.transform
  if (!Array.isArray(matrix) || matrix.length < 9) return null
  const [m00, m01, m02, m10, m11, m12, m20, m21, m22] = matrix
  if (m01 !== 0 || m10 !== 0 || m20 !== 0 || m21 !== 0 || m22 === 0) return null
  const sx = m00 / m22
  const sy = m11 / m22
  const tx = m02 / m22
  const ty = m12 / m22
  if (!(sx > 0) || !(sy > 0)) return null
  return sx === 1 && sy === 1 && tx === 0 && ty === 0 ? null : { sx, sy, tx, ty }
}

export const transform_rect = (transform, x, y, width, height) => ({
  x: transform.sx * x + transform.tx,
  y: transform.sy * y + transform.ty,
  width: transform.sx * width,
  height: transform.sy * height,
})

const local_mask_rect = (dest, mask, dstRect) => {
  const target = dstRect ?? dest.box
  return { x: target.x - dest.box.x, y: target.y - dest.box.y, width: target.width, height: target.height }
}

const mask_opts_for = (dest, mask, linear, dstRect) => {
  const filter = linear || mask?.constant === true ? 'linear' : (dest.filter ?? 'nearest')
  if (mask === null) return { clip: dest.clip, filter }
  const rect = mask.local === true ? local_mask_rect(dest, mask, dstRect) : mask.rect
  return { clip: dest.clip, filter, mask: mask.image, maskSrc: rect }
}

export const mask_opts = (dest, mask, linear = false, dstRect = null) =>
  mask_opts_for(dest, mask, linear, dstRect)

export const constant_mask = (state, mask) => {
  if (mask === null) return null
  if (mask.alpha !== undefined) {
    return { image: alpha_texture(state, mask.alpha), rect: { x: 0, y: 0, width: 1, height: 1 }, constant: true }
  }
  return mask
}

export const draw_image = (ctx, dest, picture, layer, mask, coords) =>
  repeat_image(ctx, dest, layer, coords, picture.values.repeat ?? REPEAT.None, constant_mask(ctx.state, mask), axis_transform(picture))

export const draw_coverage_image = (ctx, dest, picture, layer, coords, coverage) =>
  repeat_image(ctx, dest, layer, coords, picture.values.repeat ?? REPEAT.None, coverage, axis_transform(picture))

const alpha_texture = (state, alpha) => {
  const renderer = render_of(state).renderer_of(state)
  if (renderer === null) return null
  const cache = state.alphaMasks ?? (state.alphaMasks = new Map())
  const key = Math.max(0, Math.min(FULL, Math.round(alpha * FULL)))
  const cached = cache.get(key)
  if (cached !== undefined && cached.renderer === renderer) return cached.image
  const image = renderer.image(1, 1, 9)
  if (image === null || image === undefined || image instanceof Error) return null
  renderer.queue({ kind: 'upload', image, x: 0, y: 0, width: 1, height: 1, stride: 1, bytes: new Uint8Array([key]) })
  cache.set(key, { renderer, image })
  return image
}

const mod = (value, size) => ((value % size) + size) % size

const axis_segments = (start, size, length, repeat) => {
  const segments = []
  if (!(size > 0) || !(length > 0)) return segments
  if (repeat === REPEAT.Normal) {
    let offset = 0
    let cursor = mod(start, size)
    while (offset < length) {
      const run = Math.min(size - cursor, length - offset)
      segments.push({ offset, src: cursor, width: run })
      offset += run
      cursor = 0
    }
    return segments
  }
  let offset = 0
  let phase = mod(start, size * 2)
  while (offset < length) {
    if (phase < size) {
      const run = Math.min(size - phase, length - offset)
      segments.push({ offset, src: phase, width: run })
      offset += run
      phase += run
    } else {
      const run = Math.min(size * 2 - phase, length - offset)
      const local = Math.min(size * 2 - phase, size - 1)
      segments.push({ offset, src: local + 1, width: -run })
      offset += run
      phase += run
      if (phase >= size * 2) phase = 0
    }
  }
  return segments
}

const paint_piece = (ctx, dest, image, src, dst, mask) =>
  render_of(ctx.state).image(ctx.state, dest.target, image, src, dst, dest.blend, mask_opts_for(dest, mask, false, dst))

const paint_scaled = (ctx, dest, image, coords, mask, transform) => {
  const box = dest.box
  const src = transform_rect(transform, coords.srcX, coords.srcY, box.width, box.height)
  paint_piece(ctx, dest, image, src, box, mask)
}

const repeat_image = (ctx, dest, layer, coords, repeat, mask, transform) => {
  const image = layer.image
  const box = dest.box
  if (transform !== null && (transform.sx !== 1 || transform.sy !== 1)) {
    paint_scaled(ctx, dest, image, coords, mask, transform)
    return
  }
  const srcX = coords.srcX + (transform?.tx ?? 0)
  const srcY = coords.srcY + (transform?.ty ?? 0)
  if (repeat === REPEAT.Pad) {
    const src = { x: srcX, y: srcY, width: box.width, height: box.height }
    paint_piece(ctx, dest, image, src, box, mask)
    return
  }
  if (repeat !== REPEAT.Normal && repeat !== REPEAT.Reflect) {
    const anchored = { x: box.x - srcX, y: box.y - srcY, width: image.width, height: image.height }
    const valid = intersect_rect(box, anchored)
    if (valid === null) return
    const src = {
      x: srcX + (valid.x - box.x),
      y: srcY + (valid.y - box.y),
      width: valid.width,
      height: valid.height,
    }
    paint_piece(ctx, dest, image, src, valid, mask)
    return
  }
  const columns = axis_segments(srcX, image.width, box.width, repeat)
  const rows = axis_segments(srcY, image.height, box.height, repeat)
  if (columns.length * rows.length > MAX_TILES) {
    const src = { x: srcX, y: srcY, width: box.width, height: box.height }
    paint_piece(ctx, dest, image, src, box, mask)
    return
  }
  for (const row of rows) {
    for (const column of columns) {
      const src = { x: column.src, y: row.src, width: column.width, height: row.width }
      const dst = {
        x: box.x + column.offset, y: box.y + row.offset,
        width: Math.abs(column.width), height: Math.abs(row.width),
      }
      paint_piece(ctx, dest, image, src, dst, mask)
    }
  }
}
