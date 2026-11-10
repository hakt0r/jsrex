// rt:workers bridge — the single `core.op` seam and the runtime identity query.

/** Whether the jsrex runtime bridge (`core.op`) is available. */
export function hasCore() {
  return Boolean(globalThis.core) && typeof globalThis.core.op === 'function'
}

/** Call a native op, or fail loudly if we are not on the jsrex runtime. */
export function op(name, ...args) {
  const bridge = globalThis.core
  if (!bridge || typeof bridge.op !== 'function') {
    throw new Error(`rt:workers: ${name} requires the jsrex runtime (no core.op bridge)`)
  }
  return bridge.op(name, ...args)
}

/**
 * Whether this runtime is a worker (it has a `parentPort`). Used by `rt:net`'s
 * `serve({ threads })` to tell a cluster worker replica from the main runtime.
 */
export function isWorker() {
  if (typeof globalThis.__jsrexIsWorker === 'boolean') return globalThis.__jsrexIsWorker
  const bridge = globalThis.core
  if (!bridge || typeof bridge.op !== 'function') return false
  return bridge.op('op_worker_is_worker') === true
}
