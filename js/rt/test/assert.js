// A small Node-assert-compatible facade over `expect`, so the existing smoke
// suites can move off `node:assert` without rewriting every assertion at once.
//
// It is exported from `test:runner` as `assert`. New tests should prefer the
// matchers directly; this exists to keep the migration honest and mechanical.

import { expect } from './expect.js'
import { equals } from './equals.js'
import { inspect } from './diff.js'

const withMessage = (message, error) => {
  if (message) error.message = `${message}\n${error.message}`
  return error
}

const fail = (message) => {
  throw new Error(message ?? 'assertion failed')
}

const attempt = (message, work) => {
  try {
    return work()
  } catch (error) {
    throw withMessage(message, error)
  }
}

const equal = (actual, expected, message) =>
  attempt(message, () => expect(actual).toBe(expected))

const notEqual = (actual, expected, message) =>
  attempt(message, () => expect(actual).not.toBe(expected))

const deepEqual = (actual, expected, message) =>
  attempt(message, () => expect(actual).toStrictEqual(expected))

const notDeepEqual = (actual, expected, message) =>
  attempt(message, () => expect(actual).not.toStrictEqual(expected))

const ok = (value, message) => {
  if (!value) fail(message ?? `expected ${inspect(value)} to be truthy`)
}

const match = (value, pattern, message) =>
  attempt(message, () => expect(String(value)).toMatch(pattern))

const doesNotMatch = (value, pattern, message) =>
  attempt(message, () => expect(String(value)).not.toMatch(pattern))

const thrownMatches = (error, expected) => {
  if (expected === undefined) return true
  const message = error?.message ?? String(error)
  if (typeof expected === 'string') return message.includes(expected)
  if (expected instanceof RegExp) {
    expected.lastIndex = 0
    return expected.test(message)
  }
  if (typeof expected === 'function') {
    const isClass = expected === Error || expected.prototype instanceof Error
    return isClass ? error instanceof expected : expected(error) === true
  }
  for (const key of Object.keys(expected)) {
    const want = expected[key]
    const got = error?.[key]
    if (want instanceof RegExp) {
      want.lastIndex = 0
      if (!want.test(String(got))) return false
    } else if (!equals(want, got)) {
      return false
    }
  }
  return true
}

const describeError = (error) =>
  error instanceof Error ? `${error.name}: ${error.message}` : inspect(error)

const throws = (work, expected, message) => {
  if (typeof work !== 'function') fail('assert.throws expects a function')
  let error
  let threw = false
  try {
    work()
  } catch (caught) {
    threw = true
    error = caught
  }
  if (!threw) fail(message ?? 'expected the function to throw')
  if (!thrownMatches(error, expected)) {
    fail(`${message ? `${message}\n` : ''}unexpected error: ${describeError(error)}`)
  }
}

const doesNotThrow = (work, message) => {
  try {
    work()
  } catch (error) {
    fail(`${message ? `${message}\n` : ''}expected no throw, got ${describeError(error)}`)
  }
}

const rejects = async (value, expected, message) => {
  const promise = typeof value === 'function' ? value() : value
  let error
  let rejected = false
  try {
    await promise
  } catch (caught) {
    rejected = true
    error = caught
  }
  if (!rejected) fail(message ?? 'expected the promise to reject')
  if (!thrownMatches(error, expected)) {
    fail(`${message ? `${message}\n` : ''}unexpected rejection: ${describeError(error)}`)
  }
}

const ifError = (value) => {
  if (value) fail(`unexpected error: ${describeError(value)}`)
}

export const assert = {
  equal,
  strictEqual: equal,
  notEqual,
  notStrictEqual: notEqual,
  deepEqual,
  deepStrictEqual: deepEqual,
  notDeepEqual,
  ok,
  match,
  doesNotMatch,
  throws,
  doesNotThrow,
  rejects,
  ifError,
  fail,
}
