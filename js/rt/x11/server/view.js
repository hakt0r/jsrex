// view — the logical coordinate space clients see when magnify mode is on.
// Physical pixels stay the compositor's unit; every mapping is explicit so an
// inactive view costs no floating-point arithmetic.

const MIN_SCALE = 0.5
const MAX_SCALE = 4
const MAX_MILLI = 100000
const DEFAULT_MILLI = 1000

const point = (x, y) => ({ x, y })
const copy_rect = (rect) => ({ ...rect })

const scaled_rect = (scale) => (rect) => ({
  x: Math.round(rect.x * scale),
  y: Math.round(rect.y * scale),
  width: Math.round(rect.width * scale),
  height: Math.round(rect.height * scale),
})

const usable_milli = (milli) => Number.isFinite(milli) && milli > 0 && milli <= MAX_MILLI

const scale_of = (milli) => {
  if (!usable_milli(Number(milli))) return null
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, milli / 1000))
}

const usable_size = (width, height) => Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0

export const identity_view = () => ({ active: false, scale: 1 })

const sized_identity = (width, height) => ({
  ...identity_view(),
  width,
  height,
  toLogical: point,
  toPhysical: point,
  rect: copy_rect,
})

export const create_view = ({ physicalWidth, physicalHeight, milli = DEFAULT_MILLI, active = false }) => {
  const width = Number(physicalWidth)
  const height = Number(physicalHeight)
  if (!usable_size(width, height)) return identity_view()
  if (!active) return sized_identity(width, height)
  const scale = scale_of(milli)
  if (scale === null) return identity_view()
  return {
    active: true,
    scale,
    width: Math.round(width / scale),
    height: Math.round(height / scale),
    toLogical: (x, y) => point(Math.round(Number(x) / scale), Math.round(Number(y) / scale)),
    toPhysical: (x, y) => point(Math.round(Number(x) * scale), Math.round(Number(y) * scale)),
    rect: scaled_rect(scale),
  }
}

export const apply_view = (state, physical) => {
  const width = Number(physical?.width)
  const height = Number(physical?.height)
  const active = state.config?.magnify === true
  state.view = active && usable_size(width, height)
    ? create_view({ physicalWidth: width, physicalHeight: height, milli: state.scale?.milli ?? DEFAULT_MILLI, active: true })
    : identity_view()
  return state.view
}
