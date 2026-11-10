// Snapshot bookkeeping: one file per test module, keys qualified by the current
// test name so parallel suites inside a file cannot collide.

const op = (name, ...args) => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(`${name} needs the jsrex runtime`)
  }
  return core.op(name, ...args)
}

let current = ''
let counters = new Map()

export const beginTest = (name) => {
  current = name
  counters = new Map()
}

export const snapshot = (value, name = 'snapshot') => {
  const count = (counters.get(name) ?? 0) + 1
  counters.set(name, count)
  const key = `${current} — ${name} ${count}`
  return op('op_test_snapshot', key, value)
}
