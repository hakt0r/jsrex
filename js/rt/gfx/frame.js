export const FLAG = Object.freeze({ BLOOM: 1, SCANLINES: 2, VIGNETTE: 4, FXAA: 8 })
export const KIND = Object.freeze({ LIT: 0, UNLIT: 1, GRID: 2 })
export const STYLE = Object.freeze({
  PLAIN: 0,
  ASPHALT: 1,
  CONCRETE: 2,
  BRICK: 3,
  METAL: 4,
  DIRT: 5,
  WINDOWS: 6,
  HAZARD: 7,
  RIBBED: 8,
})

const HEADER_BYTES = 112
const VIEW_BYTES = 80
const INSTANCE_BYTES = 104
const OVERLAY_BYTES = 32
const MAGIC = 0x3146474e
const VERSION = 1
const OVERLAY_RECT = 0
const OVERLAY_TEXT = 1

const DEFAULT_CLEAR = [0.01, 0.012, 0.03, 1]
const DEFAULT_FOG = [0.02, 0.01, 0.05, 0.006]
const DEFAULT_SUN = [0.3, 0.8, 0.2, 1]
const DEFAULT_AMBIENT = [0.25, 0.25, 0.35, 0.4]
const DEFAULT_UP = [0, 1, 0]
const DEFAULT_TINT = [1, 1, 1, 1]
const WHITE = [1, 1, 1, 1]

const encoder = new globalThis.TextEncoder()

const encode_utf8 = (text) => encoder.encode(String(text))
const utf8_length = (text) => encode_utf8(text).length

const vec4 = (values, fallback) => [0, 1, 2, 3].map((i) => values?.[i] ?? fallback[i])
const vec3 = (values, fallback = [0, 0, 0]) => [0, 1, 2].map((i) => values?.[i] ?? fallback[i])

const clamp_byte = (value) => Math.max(0, Math.min(255, Math.round(value)))

export const packColor = (r, g, b, a = 255) =>
  ((clamp_byte(r) | (clamp_byte(g) << 8) | (clamp_byte(b) << 16) | (clamp_byte(a) << 24)) >>> 0)

const pack_color = (color) => {
  if (typeof color === 'number') return color >>> 0
  const [r, g, b, a = 1] = color
  return packColor(r * 255, g * 255, b * 255, a * 255)
}

export const textWidth = (text, size, aspect) => (String(text).length * size * 0.75) / aspect

export const createFrame = (opts = {}) => ({
  clear: vec4(opts.clear, DEFAULT_CLEAR),
  fog: vec4(opts.fog, DEFAULT_FOG),
  sun: vec4(opts.sun, DEFAULT_SUN),
  ambient: vec4(opts.ambient, DEFAULT_AMBIENT),
  time: opts.time ?? 0,
  flags: opts.flags ?? (FLAG.BLOOM | FLAG.FXAA),
  views: [],
  instances: [],
  overlays: [],
  text: '',
})

const view_record = (view) => {
  const { rect, eye, target, up = DEFAULT_UP, fov = 0.95, near = 0.1, far = 500 } = view
  return { rect: vec4(rect, [0, 0, 1, 1]), eye: vec3(eye), target: vec3(target), up: vec3(up), fov, near, far }
}

export const addView = (frame, view) => {
  frame.views.push(view_record(view))
  return frame
}

const finite_style = (value) => (Number.isFinite(value) ? value : 0)

const instance_record = (instance) => {
  const { mesh, model, tint = DEFAULT_TINT, emissive = 0, kind = KIND.LIT, viewMask = 0 } = instance
  if (!model || model.length !== 16) throw new RangeError('rt:gfx: model must have 16 floats')
  return {
    mesh,
    viewMask,
    tint: vec4(tint, DEFAULT_TINT),
    model: Array.from(model),
    emissive,
    kind,
    style: finite_style(instance.style),
  }
}

export const addInstance = (frame, instance) => {
  frame.instances.push(instance_record(instance))
  return frame
}

const overlay_record = (kind, color, x, y, w, h, textOffset = 0, textLen = 0) => ({
  kind,
  color: pack_color(color),
  x,
  y,
  w,
  h,
  textOffset,
  textLen,
})

export const addRect = (frame, rect) => {
  const { x, y, w, h, color = WHITE } = rect
  frame.overlays.push(overlay_record(OVERLAY_RECT, color, x, y, w, h))
  return frame
}

export const addText = (frame, item) => {
  const { text, x, y, size, color = WHITE } = item
  const value = String(text)
  const textOffset = utf8_length(frame.text)
  const textLen = utf8_length(value)
  frame.text += value
  frame.overlays.push(overlay_record(OVERLAY_TEXT, color, x, y, size, 0, textOffset, textLen))
  return frame
}

const write_floats = (view, offset, values, count) => {
  for (let i = 0; i < count; i++) view.setFloat32(offset + i * 4, values?.[i] ?? 0, true)
}

const write_vec3 = (view, offset, values) => {
  write_floats(view, offset, values, 3)
  view.setFloat32(offset + 12, 0, true)
}

const write_counts = (view, frame, text_bytes) => {
  view.setUint32(0, MAGIC, true)
  view.setUint32(4, VERSION, true)
  view.setUint32(8, frame.views.length, true)
  view.setUint32(12, frame.instances.length, true)
  view.setUint32(16, frame.overlays.length, true)
  view.setUint32(20, frame.flags ?? 0, true)
  view.setUint32(24, text_bytes, true)
  view.setUint32(28, 0, true)
}

const write_globals = (view, frame) => {
  write_floats(view, 32, frame.clear, 4)
  write_floats(view, 48, frame.fog, 4)
  write_floats(view, 64, frame.sun, 4)
  write_floats(view, 80, frame.ambient, 4)
  view.setFloat32(96, frame.time ?? 0, true)
}

const write_view = (view, offset, item) => {
  write_floats(view, offset, item.rect, 4)
  write_vec3(view, offset + 16, item.eye)
  write_vec3(view, offset + 32, item.target)
  write_vec3(view, offset + 48, item.up)
  write_floats(view, offset + 64, [item.fov, item.near, item.far], 3)
  view.setFloat32(offset + 76, 0, true)
}

const write_instance = (view, offset, item) => {
  view.setUint32(offset, item.mesh, true)
  view.setUint32(offset + 4, item.viewMask, true)
  write_floats(view, offset + 8, item.tint, 4)
  write_floats(view, offset + 24, item.model, 16)
  write_floats(view, offset + 88, [item.emissive, item.kind, finite_style(item.style), 0], 4)
}

const write_overlay = (view, offset, item, text_base) => {
  const is_text = item.kind === OVERLAY_TEXT
  view.setUint32(offset, item.kind, true)
  view.setUint32(offset + 4, item.color >>> 0, true)
  write_floats(view, offset + 8, [item.x, item.y, item.w, item.h], 4)
  view.setUint32(offset + 24, is_text ? text_base + item.textOffset : 0, true)
  view.setUint32(offset + 28, is_text ? item.textLen : 0, true)
}

const frame_layout = (frame, text_length) => {
  const view_base = HEADER_BYTES
  const instance_base = view_base + frame.views.length * VIEW_BYTES
  const overlay_base = instance_base + frame.instances.length * INSTANCE_BYTES
  const text_base = overlay_base + frame.overlays.length * OVERLAY_BYTES
  return { view_base, instance_base, overlay_base, text_base, total: text_base + text_length }
}

export const encodeFrame = (frame) => {
  const text = encode_utf8(frame.text ?? '')
  const layout = frame_layout(frame, text.length)
  const buffer = new ArrayBuffer(layout.total)
  const view = new DataView(buffer)
  write_counts(view, frame, text.length)
  write_globals(view, frame)
  frame.views.forEach((item, i) => write_view(view, layout.view_base + i * VIEW_BYTES, item))
  frame.instances.forEach((item, i) => write_instance(view, layout.instance_base + i * INSTANCE_BYTES, item))
  const overlays = frame.overlays
  overlays.forEach((item, i) => write_overlay(view, layout.overlay_base + i * OVERLAY_BYTES, item, layout.text_base))
  const bytes = new Uint8Array(buffer)
  bytes.set(text, layout.text_base)
  return bytes
}
