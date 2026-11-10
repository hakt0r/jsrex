const op = (name, ...args) => globalThis.core.op(name, ...args)

export const transform = async (source, name = 'inline.jsx', import_source = '') =>
  op('op_core_transform_jsx', String(source), String(name), String(import_source))
