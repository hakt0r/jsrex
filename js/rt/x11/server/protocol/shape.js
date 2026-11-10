// SHAPE 1.1 minor opcodes, combine operations and shape kinds.

export const SHAPE = Object.freeze({
  QueryVersion: 0,
  Rectangles: 1,
  Mask: 2,
  Combine: 3,
  Offset: 4,
  QueryExtents: 5,
  SelectInput: 6,
  InputSelected: 7,
  GetRectangles: 8,
})

export const SHAPE_OP = Object.freeze({
  Set: 0,
  Union: 1,
  Intersect: 2,
  Subtract: 3,
  Invert: 4,
})

export const SHAPE_KIND = Object.freeze({
  Bounding: 0,
  Clip: 1,
  Input: 2,
})

export const SHAPE_EVENT = Object.freeze({
  Notify: 0,
})

export const SHAPE_NOTIFY_MASK = Object.freeze({
  Notify: 1 << 0,
})
