export const OPS = Object.freeze({
  AVAILABLE: 'op_gfx_available',
  OPEN: 'op_gfx_open',
  CLOSE: 'op_gfx_close',
  QUIT: 'op_gfx_quit',
  SET_FULLSCREEN: 'op_gfx_set_fullscreen',
  MESH_CREATE: 'op_gfx_mesh_create',
  MESH_DESTROY: 'op_gfx_mesh_destroy',
  SUBMIT: 'op_gfx_submit',
  INPUT: 'op_gfx_input',
  INFO: 'op_gfx_info',
})

export const op = (name, ...args) => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(
      `rt:gfx: "${name}" needs the jsrex runtime (core.op is unavailable). ` +
        'This module only runs inside jsrex.',
    )
  }
  return core.op(name, ...args)
}
