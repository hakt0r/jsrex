// damage — per-drawable damage accumulation and the protocol's dirty set.

import { intersect } from './regions.js'

export const create_damage = (state, client, id, drawable) => {
  const record = { type: 'damage', id, owner: client.id, drawable, rects: [], level: 0, notify: true }
  state.damage.set(id, record)
  state.resources.set(id, record)
  record.add = (box) => add_damage(record, box)
  return record
}

export const destroy_damage = (state, id) => {
  state.damage.delete(id)
  state.resources.delete(id)
}

export const add_damage = (record, box) => {
  if (!record || box === null) return
  record.rects.push(box)
}

export const subtract_damage = (record, boxes) => {
  if (!record) return
  let current = record.rects
  for (const cut of boxes) {
    current = current.flatMap((piece) => {
      const x = Math.max(piece.x, cut.x)
      const y = Math.max(piece.y, cut.y)
      const right = Math.min(piece.x + piece.width, cut.x + cut.width)
      const bottom = Math.min(piece.y + piece.height, cut.y + cut.height)
      if (right <= x || bottom <= y) return [piece]
      const out = []
      if (y > piece.y) out.push({ x: piece.x, y: piece.y, width: piece.width, height: y - piece.y })
      if (bottom < piece.y + piece.height) out.push({ x: piece.x, y: bottom, width: piece.width, height: piece.y + piece.height - bottom })
      if (x > piece.x) out.push({ x: piece.x, y, width: x - piece.x, height: bottom - y })
      if (right < piece.x + piece.width) out.push({ x: right, y, width: piece.x + piece.width - right, height: bottom - y })
      return out
    })
  }
  record.rects = current
}

/**
 * Record drawing into `drawable` for every damage object attached to it, and
 * hand the rectangle to the consumer, which owns the compositor flush.
 */
export const mark_damage = (state, drawableId, x, y, width, height) => {
  if (width <= 0 || height <= 0) return
  const box = { x, y, width, height }
  if (state.drawableBounds !== undefined) {
    const bounds = state.drawableBounds(drawableId)
    if (bounds !== null) {
      const clipped = intersect([box], [bounds])[0]
      if (clipped === undefined) return
      box.x = clipped.x
      box.y = clipped.y
      box.width = clipped.width
      box.height = clipped.height
    }
  }
  for (const record of state.damage.values()) {
    if (record.drawable === drawableId) add_damage(record, box)
  }
  state.pendingDamage.push({ drawable: drawableId, ...box })
  state.flushRequested = true
}

export const take_pending = (state) => {
  const pending = state.pendingDamage
  state.pendingDamage = []
  return pending
}
