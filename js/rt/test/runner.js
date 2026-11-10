// test:runner — suite registration, lifecycle execution and reporting.
//
// Static imports evaluate before this body, so mocking is handled by the
// generated prelude (`mock.__finalize`) and the runtime loader; this module only
// schedules suites, runs hooks, and turns thrown values into one JSON report.

import { expect } from './expect.js'
import { assert } from './assert.js'
import { fn, spyOn, mock } from './mock.js'
import { beginTest } from './snapshot.js'
import { inspect } from './diff.js'

export { expect, fn, spyOn, mock, assert }

const runtimeCore = globalThis.core

const now = () => globalThis.performance?.now?.() ?? Date.now()

const SIZES = ['xxs', 'xs', 's', 'm', 'l', 'xl']

const BUDGETS = [2_000, 2_000, 2_000, 5_000, 10_000, 30_000]
const DEFAULT_TIMEOUT = 5_000

const config = { url: '', bail: false, timeout: null, filter: null, below: null }

const rank = (size) => SIZES.indexOf(size)

const knownSize = (size) => {
  if (SIZES.includes(size)) return size
  throw new Error(`unknown test size '${size}' (expected ${SIZES.join(', ')})`)
}

const budgetOf = (size) => BUDGETS[rank(size)]

const declareSize = (record, size) => {
  record.weight = knownSize(size)
  return record
}

// Sizes resolve late: `.size()` is chained off the value `describe()`/`test()`
// returns, which is only available after the body has registered its children.
const sizeOf = (record) => {
  for (let cursor = record; cursor; cursor = cursor.parent) if (cursor.weight) return cursor.weight
  return SIZES[0]
}

const makeSuite = (name, parent) => {
  const suite = {
    kind: 'suite',
    name,
    parent,
    entries: [],
    hooks: { beforeAll: [], afterAll: [], beforeEach: [], afterEach: [] },
    skip: false,
    only: false,
    todo: false,
    weight: null,
  }
  suite.size = (size) => declareSize(suite, size)
  return suite
}

const root = makeSuite('', null)
let current = root
let hasOnly = false

const registerSuite = (name, body, options) => {
  const suite = makeSuite(name, current)
  suite.skip = Boolean(options.skip)
  suite.only = Boolean(options.only)
  suite.todo = Boolean(options.todo)
  if (suite.only) hasOnly = true
  current.entries.push(suite)
  if (typeof body === 'function' && !suite.todo) {
    const previous = current
    current = suite
    try {
      body()
    } finally {
      current = previous
    }
  }
  return suite
}

export const describe = (name, body) => registerSuite(name, body, {})
describe.skip = (name, body) => registerSuite(name, body, { skip: true })
describe.only = (name, body) => registerSuite(name, body, { only: true })
describe.todo = (name) => registerSuite(name, undefined, { todo: true })

const registerTest = (name, body, options) => {
  const test = {
    kind: 'test',
    name,
    body,
    parent: current,
    skip: Boolean(options.skip),
    only: Boolean(options.only),
    todo: Boolean(options.todo) || typeof body !== 'function',
    concurrent: Boolean(options.concurrent),
    timeout: options.timeout,
    weight: null,
  }
  test.size = (size) => declareSize(test, size)
  if (test.only) hasOnly = true
  current.entries.push(test)
  return test
}

export const test = (name, body, options = {}) => registerTest(name, body, options)
test.skip = (name, body) => registerTest(name, body, { skip: true })
test.only = (name, body) => registerTest(name, body, { only: true })
test.todo = (name) => registerTest(name, undefined, { todo: true })
test.concurrent = (name, body) => registerTest(name, body, { concurrent: true })

export const it = test

const addHook = (kind) => (body) => {
  current.hooks[kind].push(body)
}

export const beforeEach = addHook('beforeEach')
export const afterEach = addHook('afterEach')
export const beforeAll = addHook('beforeAll')
export const afterAll = addHook('afterAll')

const captured = []
let capturing = false

const record = (level, args) => {
  if (!capturing) return
  const text = args
    .map((arg) => (typeof arg === 'string' ? arg : inspect(arg)))
    .join(' ')
  captured.push(`${level}: ${text}`)
}

for (const level of ['log', 'info', 'debug', 'warn', 'error', 'trace']) {
  console[level] = (...args) => record(level, args)
}

const startCapture = () => {
  captured.length = 0
  capturing = true
}

const takeLogs = () => {
  capturing = false
  return captured.splice(0, captured.length)
}

const cleanStack = (stack) => {
  if (typeof stack !== 'string') return ''
  return stack
    .split('\n')
    .filter((line) => {
      if (!line.trim().startsWith('at ')) return true
      return !/\/js\/rt\/test\/|jsrex:internal|jsrex-test:prelude/.test(line)
    })
    .join('\n')
}

const describeError = (error) => ({
  name: error?.name ?? 'Error',
  message: error?.message ?? String(error),
  stack: cleanStack(error?.stack),
})

const suitePath = (suite) => {
  const parts = []
  for (let cursor = suite; cursor && cursor.parent; cursor = cursor.parent) parts.unshift(cursor.name)
  return parts
}

const fullName = (suite, name) => [...suitePath(suite), name].filter(Boolean).join(' > ')

const chain = (suite, key) => {
  for (let cursor = suite; cursor; cursor = cursor.parent) {
    if (cursor[key]) return true
  }
  return false
}

const selected = (suite, test) => {
  if (hasOnly && !test.only && !chain(suite, 'only')) return false
  if (config.filter && !fullName(suite, test.name).includes(config.filter)) return false
  return true
}

const beyondLimit = (size) => config.below !== null && rank(size) > rank(config.below)

const collect = (suite, out = []) => {
  for (const entry of suite.entries) {
    if (entry.kind === 'suite') collect(entry, out)
    else out.push(entry)
  }
  return out
}

const withTimeout = (work, ms, label) => {
  let timer
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => {
      const error = new Error(`${label} timed out after ${ms}ms`)
      error.timedOut = true
      reject(error)
    }, ms)
  })
  return Promise.race([work, late]).finally(() => clearTimeout(timer))
}

const stageTimeout = (size) => config.timeout ?? Math.max(DEFAULT_TIMEOUT, budgetOf(size))

const runBody = async (test, ancestors, timeout, label) => {
  const before = ancestors.flatMap((suite) => suite.hooks.beforeEach)
  const after = ancestors.flatMap((suite) => suite.hooks.afterEach).reverse()
  let failure
  for (const hook of before) {
    try {
      await withTimeout(hook(), timeout, `${label} > beforeEach`)
    } catch (error) {
      failure = error
      break
    }
  }
  if (!failure) {
    try {
      await test.body()
    } catch (error) {
      failure = error
    }
  }
  for (const hook of after) {
    try {
      await withTimeout(hook(), timeout, `${label} > afterEach`)
    } catch (error) {
      failure ??= error
    }
  }
  if (failure) throw failure
}

const skipped = (test, status) => ({
  name: fullName(test.parent, test.name),
  size: sizeOf(test),
  status,
  duration: 0,
  logs: [],
})

const runTest = async (suite, test, ancestors) => {
  const size = sizeOf(test)
  const record = { name: fullName(suite, test.name), size, status: 'passed', duration: 0, logs: [] }
  if (test.todo) return { ...record, status: 'todo' }
  if (test.skip || chain(suite, 'skip') || beyondLimit(size) || !selected(suite, test)) {
    return { ...record, status: 'skipped' }
  }
  beginTest(record.name)
  startCapture()
  const started = now()
  const timeout = test.timeout ?? stageTimeout(size)
  try {
    await withTimeout(runBody(test, ancestors, timeout, record.name), timeout, record.name)
  } catch (error) {
    record.status = 'failed'
    record.error = describeError(error)
    if (error?.timedOut) record.timedOut = true
  } finally {
    record.duration = now() - started
    record.logs = takeLogs()
    record.budget = budgetOf(size)
    record.slow = record.duration > record.budget
  }
  return record
}

const runEntries = async (suite, ancestors, records) => {
  let concurrent = []
  const flush = async () => {
    if (concurrent.length === 0) return
    const batch = concurrent
    concurrent = []
    const done = await Promise.all(batch.map((test) => runTest(suite, test, ancestors)))
    records.push(...done)
  }
  for (const entry of suite.entries) {
    if (entry.kind === 'suite') {
      await flush()
      await runSuite(entry, [...ancestors, suite], records)
    } else if (entry.concurrent) {
      concurrent.push(entry)
    } else {
      await flush()
      records.push(await runTest(suite, entry, [...ancestors, suite]))
    }
    if (config.bail && records.some((item) => item.status === 'failed')) {
      await flush()
      return
    }
  }
  await flush()
}

const runSuite = async (suite, ancestors, records) => {
  const path = suitePath(suite).join(' > ') || 'suite'
  if (chain(suite, 'skip') || chain(suite, 'todo')) {
    const status = chain(suite, 'todo') ? 'todo' : 'skipped'
    for (const test of collect(suite)) records.push(skipped(test, status))
    return
  }
  const size = sizeOf(suite)
  const timeout = stageTimeout(size)
  let failure
  for (const hook of suite.hooks.beforeAll) {
    try {
      await withTimeout(hook(), timeout, `${path} > beforeAll`)
    } catch (error) {
      failure = error
      break
    }
  }
  if (failure) {
    records.push({
      name: `${path} > beforeAll`,
      size,
      status: 'failed',
      duration: 0,
      logs: takeLogs(),
      error: describeError(failure),
      timedOut: failure?.timedOut === true,
    })
    for (const test of collect(suite)) records.push(skipped(test, 'skipped'))
  } else {
    await runEntries(suite, ancestors, records)
  }
  for (const hook of suite.hooks.afterAll) {
    try {
      await withTimeout(hook(), timeout, `${path} > afterAll`)
    } catch (error) {
      records.push({
        name: `${path} > afterAll`,
        size,
        status: 'failed',
        duration: 0,
        logs: [],
        error: describeError(error),
        timedOut: error?.timedOut === true,
      })
    }
  }
}

const count = (tests) => {
  const counts = { passed: 0, failed: 0, skipped: 0, todo: 0 }
  for (const test of tests) counts[test.status] += 1
  return counts
}

const heaviest = (tests) => tests.reduce((size, test) => Math.max(size, rank(test.size)), 0)

const executed = (tests) => tests.filter((test) => test.status === 'passed' || test.status === 'failed')

const fileSize = (tests) => {
  const ran = executed(tests)
  return SIZES[heaviest(ran.length > 0 ? ran : tests)]
}

const finish = async () => {
  const started = now()
  const tests = []
  await runSuite(root, [], tests)
  const report = {
    file: config.url,
    size: fileSize(tests),
    tests,
    duration: now() - started,
    counts: count(tests),
  }
  if (runtimeCore && typeof runtimeCore.op === 'function') {
    runtimeCore.op('op_test_report', JSON.stringify(report))
  }
}

globalThis.__jsrexTestFinish = finish

export const __begin = (url, options = {}) => {
  config.url = url
  config.bail = Boolean(options.bail)
  config.timeout = options.timeout ?? null
  config.filter = options.filter ?? null
  config.below = options.below ?? null
}
