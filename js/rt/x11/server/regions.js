// regions — rectangle sets. X regions are unordered, non-overlapping is not
// required; containment and extents are what the protocol asks for.

export const rect = (x, y, width, height) => ({ x, y, width, height })

export const valid = (r) => r.width > 0 && r.height > 0

export const extents = (rects) => {
  let box = null
  for (const r of rects) {
    if (!valid(r)) continue
    if (box === null) {
      box = { x: r.x, y: r.y, width: r.width, height: r.height }
      continue
    }
    const right = Math.max(box.x + box.width, r.x + r.width)
    const bottom = Math.max(box.y + box.height, r.y + r.height)
    box.x = Math.min(box.x, r.x)
    box.y = Math.min(box.y, r.y)
    box.width = right - box.x
    box.height = bottom - box.y
  }
  return box
}

export const translate = (rects, dx, dy) => rects.map((r) => rect(r.x + dx, r.y + dy, r.width, r.height))

export const union = (left, right) => [...left, ...right].filter(valid)

export const intersect_rect = (a, b) => {
  const x = Math.max(a.x, b.x)
  const y = Math.max(a.y, b.y)
  const right = Math.min(a.x + a.width, b.x + b.width)
  const bottom = Math.min(a.y + a.height, b.y + b.height)
  return right > x && bottom > y ? rect(x, y, right - x, bottom - y) : null
}

export const intersect = (left, right) => {
  const out = []
  for (const a of left) {
    for (const b of right) {
      const overlap = intersect_rect(a, b)
      if (overlap !== null) out.push(overlap)
    }
  }
  return out
}

/** a − b as up to four rectangles per pair. */
export const subtract_rect = (a, b) => {
  const overlap = intersect_rect(a, b)
  if (overlap === null) return [a]
  const out = []
  if (overlap.y > a.y) out.push(rect(a.x, a.y, a.width, overlap.y - a.y))
  const bottom = a.y + a.height
  if (overlap.y + overlap.height < bottom) {
    const top = overlap.y + overlap.height
    out.push(rect(a.x, top, a.width, bottom - top))
  }
  if (overlap.x > a.x) out.push(rect(a.x, overlap.y, overlap.x - a.x, overlap.height))
  const right = a.x + a.width
  if (overlap.x + overlap.width < right) {
    const left = overlap.x + overlap.width
    out.push(rect(left, overlap.y, right - left, overlap.height))
  }
  return out
}

export const subtract = (left, right) => {
  let current = left
  for (const cut of right) current = current.flatMap((piece) => subtract_rect(piece, cut))
  return current
}

export const contains = (rects, x, y) =>
  rects.some((r) => x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)

export const invert = (rects, bounds) => subtract([bounds], rects)

export const clamp_to = (rects, bounds) =>
  rects.map((r) => intersect_rect(r, bounds)).filter((r) => r !== null)
