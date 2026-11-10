import { REPEAT } from 'rt:x11/server/protocol/render.js'
import { intersect_rect } from 'rt:x11/server/regions.js'

const FULL = 0xff
const MAX_TILES = 4096

const render_of = (state) => state.hooks.render

export const mask_opts = (dest, mask, linear = false) => {
  if (mask === null) return linear ? { clip: dest.clip, filter: 'linear' } : { clip: dest.clip }
  const filter = mask.constant === true ? 'linear' : (linear ? 'linear' : 'nearest')
  return { clip: dest.clip, filter, mask: mask.image, maskSrc: mask.rect }
}

export const constant_mask = (state, mask) => {
  if (mask === null) return null
  if (mask.alpha !== undefined) {
    return { image: alpha_texture(state, mask.alpha), rect: { x: 0, y: 0, width: 1, height: 1 }, constant: true }
  }
  return mask
}

export const draw_image = (ctx, dest, picture, layer, mask, coords) =>
  repeat_image(ctx, dest, layer, coords, picture.values.repeat ?? REPEAT.None, constant_mask(ctx.state, mask))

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

const repeat_image = (ctx, dest, layer, coords, repeat, mask) => {
  const image = layer.image
  const box = dest.box
  const opts = mask_opts(dest, mask)
  const paint_image = render_of(ctx.state).image
  if (repeat === REPEAT.Pad) {
    const src = { x: coords.srcX, y: coords.srcY, width: box.width, height: box.height }
    paint_image(ctx.state, dest.target, image, src, box, dest.blend, opts)
    return
  }
  if (repeat !== REPEAT.Normal && repeat !== REPEAT.Reflect) {
    const anchored = { x: box.x - coords.srcX, y: box.y - coords.srcY, width: image.width, height: image.height }
    const valid = intersect_rect(box, anchored)
    if (valid === null) return
    const src = {
      x: coords.srcX + (valid.x - box.x),
      y: coords.srcY + (valid.y - box.y),
      width: valid.width,
      height: valid.height,
    }
    paint_image(ctx.state, dest.target, image, src, valid, dest.blend, opts)
    return
  }
  const columns = axis_segments(coords.srcX, image.width, box.width, repeat)
  const rows = axis_segments(coords.srcY, image.height, box.height, repeat)
  if (columns.length * rows.length > MAX_TILES) {
    const src = { x: coords.srcX, y: coords.srcY, width: box.width, height: box.height }
    paint_image(ctx.state, dest.target, image, src, box, dest.blend, opts)
    return
  }
  for (const row of rows) {
    for (const column of columns) {
      const src = { x: column.src, y: row.src, width: column.width, height: row.width }
      const dst = {
        x: box.x + column.offset, y: box.y + row.offset,
        width: Math.abs(column.width), height: Math.abs(row.width),
      }
      paint_image(ctx.state, dest.target, image, src, dst, dest.blend, opts)
    }
  }
}


