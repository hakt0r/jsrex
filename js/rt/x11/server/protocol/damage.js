// DAMAGE 1.1 minor opcodes, report levels and the Notify event.

export const DAMAGE = Object.freeze({
  QueryVersion: 0,
  Create: 1,
  Destroy: 2,
  Subtract: 3,
  Add: 4,
})

export const DAMAGE_ERROR = Object.freeze({
  BadDamage: 0,
})

export const DAMAGE_EVENT = Object.freeze({
  Notify: 0,
})

export const DAMAGE_REPORT_LEVEL = Object.freeze({
  BoundingBox: 0,
  NonEmpty: 1,
})

export const DAMAGE_NOTIFY_LEVEL = Object.freeze({
  RawRectangles: 0,
  DeltaRectangles: 1,
  BoundingBox: 2,
  NonEmpty: 3,
})
