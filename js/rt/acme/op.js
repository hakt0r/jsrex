export const op = (name, ...args) => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(`rt:acme: "${name}" needs the jsrex runtime (core.op is unavailable)`)
  }
  return core.op(name, ...args)
}
