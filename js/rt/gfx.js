import { OPS, op } from './gfx/bridge.js'

export {
  FLAG,
  KIND,
  STYLE,
  addInstance,
  addRect,
  addText,
  addView,
  createFrame,
  encodeFrame,
  packColor,
  textWidth,
} from './gfx/frame.js'
export { cube, cylinder, plane, sphere } from './gfx/mesh.js'

const OPEN_DEFAULTS = Object.freeze({
  title: 'jsrex',
  width: 1024,
  height: 768,
  fullscreen: false,
  vsync: true,
  resizable: true,
})

const not_installed = () => false

export const available = () => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') return false
  // The rt:gfx module may not be installed; an unregistered op throwing is the
  // capability answer here, not a failure.
  try {
    return Boolean(core.op(OPS.AVAILABLE))
  } catch {
    return not_installed()
  }
}

export const open = (options = {}) => op(OPS.OPEN, JSON.stringify({ ...OPEN_DEFAULTS, ...options }))

export const close = (id) => op(OPS.CLOSE, id)

export const quit = () => op(OPS.QUIT)

export const setFullscreen = (id, enabled) => op(OPS.SET_FULLSCREEN, id, Boolean(enabled))

const write_floats = (view, offset, values, count) => {
  for (let i = 0; i < count; i++) view.setFloat32(offset + i * 4, values[i], true)
}

const write_indices = (view, offset, indices, count) => {
  for (let i = 0; i < count; i++) view.setUint32(offset + i * 4, indices[i], true)
}

const pack_mesh = (vertices, indices) => {
  const vertex_count = vertices.length / 8
  if (!Number.isInteger(vertex_count)) throw new RangeError('rt:gfx: vertices must hold 8 floats per vertex')
  const index_count = indices?.length ?? 0
  const buffer = new ArrayBuffer(8 + vertex_count * 32 + index_count * 4)
  const view = new DataView(buffer)
  view.setUint32(0, vertex_count, true)
  view.setUint32(4, index_count, true)
  write_floats(view, 8, vertices, vertex_count * 8)
  write_indices(view, 8 + vertex_count * 32, indices ?? [], index_count)
  return new Uint8Array(buffer)
}

export const createMesh = (id, vertices, indices = null) => op(OPS.MESH_CREATE, id, pack_mesh(vertices, indices))

export const destroyMesh = (id, meshId) => op(OPS.MESH_DESTROY, id, meshId)

const copy_bytes = (bytes) => new Uint8Array(new Uint8Array(bytes))

export const submit = (id, bytes) => op(OPS.SUBMIT, id, copy_bytes(bytes))

const parse_json = (raw) => (typeof raw === 'string' ? JSON.parse(raw) : raw)

export const pollInput = (id) => parse_json(op(OPS.INPUT, id))

export const info = (id) => parse_json(op(OPS.INFO, id))
