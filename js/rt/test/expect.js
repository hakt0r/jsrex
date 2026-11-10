// The assertion surface. Matchers throw `AssertionError`; the runner turns the
// thrown value into a reported failure, so a synchronously matcher never needs
// to be awaited.

import { equals } from './equals.js'
import { diff, inspect } from './diff.js'
import { mockState } from './mock.js'
import { snapshot } from './snapshot.js'

export class AssertionError extends Error {
  constructor(message, result) {
    super(message)
    this.name = 'AssertionError'
    this.matcherResult = result
  }
}

const ensure = (name, context, actual, expected, pass, detail) => {
  if (pass !== context.negate) return
  const prefix = `expect(received).${context.negate ? 'not.' : ''}${name}()`
  throw new AssertionError(`${prefix}\n\n${detail}`, { actual, expected, matcher: name })
}

const valueDetail = (actual, expected) => `${diff(expected, actual)}`

const pathParts = (path) =>
  Array.isArray(path) ? path : (String(path).match(/[^.[\]]+/g) ?? [])

const readPath = (value, path) => {
  let cursor = value
  for (const part of pathParts(path)) {
    if (cursor === null || cursor === undefined || !(part in Object(cursor))) {
      return { found: false, value: undefined }
    }
    cursor = cursor[part]
  }
  return { found: true, value: cursor }
}

const thrownBy = (call) => {
  try {
    call()
    return { threw: false }
  } catch (error) {
    return { threw: true, error }
  }
}

const errorMessage = (error) => (error instanceof Error ? error.message : String(error))

const matchesThrown = (error, expected) => {
  if (expected === undefined) return true
  const message = errorMessage(error)
  if (typeof expected === 'string') return message.includes(expected)
  if (expected instanceof RegExp) {
    expected.lastIndex = 0
    return expected.test(message)
  }
  if (typeof expected === 'function') {
    if (error instanceof expected) return true
    return error?.constructor === expected
  }
  if (expected instanceof Error) {
    return error?.name === expected.name && message === expected.message
  }
  return equals(expected, error)
}

const callsOf = (name, actual) => {
  const state = mockState(actual)
  if (!state) {
    throw new AssertionError(`expect(received).${name}()\n\nReceived value must be a mock or spy`)
  }
  return state.calls
}

const syncMatchers = (actual, context) => {
  const matchers = {
    toBe(expected) {
      ensure('toBe', context, actual, expected, Object.is(actual, expected), valueDetail(actual, expected))
    },
    toEqual(expected) {
      ensure('toEqual', context, actual, expected, equals(actual, expected, false), valueDetail(actual, expected))
    },
    toStrictEqual(expected) {
      ensure(
        'toStrictEqual',
        context,
        actual,
        expected,
        equals(actual, expected, true),
        valueDetail(actual, expected),
      )
    },
    toBeTruthy() {
      ensure('toBeTruthy', context, actual, true, Boolean(actual), `Received: ${inspect(actual)}`)
    },
    toBeFalsy() {
      ensure('toBeFalsy', context, actual, false, !actual, `Received: ${inspect(actual)}`)
    },
    toBeNull() {
      ensure('toBeNull', context, actual, null, actual === null, `Received: ${inspect(actual)}`)
    },
    toBeUndefined() {
      ensure(
        'toBeUndefined',
        context,
        actual,
        undefined,
        actual === undefined,
        `Received: ${inspect(actual)}`,
      )
    },
    toBeDefined() {
      ensure('toBeDefined', context, actual, undefined, actual !== undefined, 'Received: undefined')
    },
    toBeNaN() {
      ensure('toBeNaN', context, actual, NaN, Number.isNaN(actual), `Received: ${inspect(actual)}`)
    },
    toBeInstanceOf(expected) {
      ensure(
        'toBeInstanceOf',
        context,
        actual,
        expected,
        typeof expected === 'function' && actual instanceof expected,
        `Expected instance of ${expected?.name ?? inspect(expected)}\nReceived: ${inspect(actual)}`,
      )
    },
    toContain(expected) {
      let pass = false
      if (typeof actual === 'string') pass = actual.includes(expected)
      else if (Array.isArray(actual)) pass = actual.some((item) => Object.is(item, expected) || equals(item, expected))
      else if (actual instanceof Set) pass = [...actual].some((item) => equals(item, expected))
      ensure(
        'toContain',
        context,
        actual,
        expected,
        pass,
        `Expected ${inspect(actual)} to contain ${inspect(expected)}`,
      )
    },
    toHaveLength(expected) {
      ensure(
        'toHaveLength',
        context,
        actual,
        expected,
        actual != null && actual.length === expected,
        `Expected length ${expected}\nReceived: ${inspect(actual?.length)}`,
      )
    },
    toHaveProperty(path, ...expected) {
      const found = readPath(actual, path)
      const wantsValue = expected.length > 0
      const pass = found.found && (!wantsValue || equals(found.value, expected[0]))
      const detail = found.found
        ? valueDetail(found.value, expected[0])
        : `Expected object to have property ${inspect(path)}\nReceived: ${inspect(actual)}`
      ensure('toHaveProperty', context, actual, expected[0], pass, detail)
    },
    toMatch(expected) {
      const text = String(actual)
      const pass = expected instanceof RegExp ? expected.test(text) : text.includes(expected)
      ensure(
        'toMatch',
        context,
        actual,
        expected,
        pass,
        `Expected ${inspect(text)} to match ${inspect(expected)}`,
      )
    },
    toBeGreaterThan(expected) {
      ensure('toBeGreaterThan', context, actual, expected, actual > expected, valueDetail(actual, expected))
    },
    toBeGreaterThanOrEqual(expected) {
      ensure(
        'toBeGreaterThanOrEqual',
        context,
        actual,
        expected,
        actual >= expected,
        valueDetail(actual, expected),
      )
    },
    toBeLessThan(expected) {
      ensure('toBeLessThan', context, actual, expected, actual < expected, valueDetail(actual, expected))
    },
    toBeLessThanOrEqual(expected) {
      ensure(
        'toBeLessThanOrEqual',
        context,
        actual,
        expected,
        actual <= expected,
        valueDetail(actual, expected),
      )
    },
    toBeCloseTo(expected, digits = 2) {
      const tolerance = 10 ** -digits / 2
      ensure(
        'toBeCloseTo',
        context,
        actual,
        expected,
        Math.abs(actual - expected) < tolerance,
        valueDetail(actual, expected),
      )
    },
    toThrow(expected) {
      if (typeof actual !== 'function') {
        throw new AssertionError(
          'expect(received).toThrow()\n\nReceived value must be a function',
          { actual, expected, matcher: 'toThrow' },
        )
      }
      const result = thrownBy(actual)
      const pass = result.threw && matchesThrown(result.error, expected)
      const detail = result.threw
        ? `Expected error ${expected === undefined ? '' : `matching ${inspect(expected)}`}\nReceived: ${errorMessage(result.error)}`
        : 'Expected the function to throw, but it did not'
      ensure('toThrow', context, actual, expected, pass, detail)
    },
    toThrowErrorMatchingSnapshot(name) {
      const result = thrownBy(actual)
      if (!result.threw) {
        ensure('toThrowErrorMatchingSnapshot', context, actual, name, false, 'Expected the function to throw')
        return
      }
      const outcome = snapshot(errorMessage(result.error), name ?? 'toThrowErrorMatchingSnapshot')
      if (outcome.status === 'mismatch') {
        throw new AssertionError(
          `expect(received).toThrowErrorMatchingSnapshot()\n\n${diff(outcome.expected, errorMessage(result.error))}`,
          { actual: errorMessage(result.error), expected: outcome.expected, matcher: 'snapshot' },
        )
      }
    },
    toMatchSnapshot(name) {
      const value = inspect(actual)
      const outcome = snapshot(value, name ?? 'toMatchSnapshot')
      if (outcome.status === 'mismatch') {
        throw new AssertionError(
          `expect(received).toMatchSnapshot()\n\n${diff(outcome.expected, value)}`,
          { actual: value, expected: outcome.expected, matcher: 'snapshot' },
        )
      }
    },
    toHaveBeenCalled() {
      ensure(
        'toHaveBeenCalled',
        context,
        actual,
        true,
        callsOf('toHaveBeenCalled', actual).length > 0,
        `Expected mock to have been called\nReceived: ${inspect(mockState(actual)?.calls ?? [])}`,
      )
    },
    toHaveBeenCalledTimes(expected) {
      const count = callsOf('toHaveBeenCalledTimes', actual).length
      ensure(
        'toHaveBeenCalledTimes',
        context,
        actual,
        expected,
        count === expected,
        `Expected number of calls: ${expected}\nReceived: ${count}`,
      )
    },
    toHaveBeenCalledWith(...expected) {
      const calls = callsOf('toHaveBeenCalledWith', actual)
      const pass = calls.some((args) => equals(args, expected))
      ensure(
        'toHaveBeenCalledWith',
        context,
        actual,
        expected,
        pass,
        `Expected call with ${inspect(expected)}\nReceived calls: ${inspect(calls)}`,
      )
    },
    toHaveBeenLastCalledWith(...expected) {
      const calls = callsOf('toHaveBeenLastCalledWith', actual)
      const last = calls[calls.length - 1] ?? []
      ensure(
        'toHaveBeenLastCalledWith',
        context,
        actual,
        expected,
        equals(last, expected),
        `Expected last call with ${inspect(expected)}\nReceived: ${inspect(last)}`,
      )
    },
  }
  return matchers
}

const withNot = (list, actual, context) => {
  Object.defineProperty(list, 'not', {
    enumerable: false,
    get: () => syncMatchers(actual, { ...context, negate: !context.negate }),
  })
  return list
}

const settleResolve = async (promise) => {
  try {
    return { ok: true, value: await promise }
  } catch (error) {
    return { ok: false, error }
  }
}

const asyncMatchers = (promise, context, mode) => {
  const list = {}
  const names = Object.keys(syncMatchers(undefined, context))
  for (const name of names) {
    list[name] = async (...args) => {
      const outcome = await settleResolve(promise)
      if (mode === 'resolves') {
        if (!outcome.ok) {
          throw new AssertionError(
            `expect(received).resolves.${name}()\n\nReceived promise rejected instead of resolved:\n${errorMessage(outcome.error)}`,
            { actual: outcome.error, expected: args[0], matcher: name },
          )
        }
        if (name === 'toThrow' || name === 'toThrowErrorMatchingSnapshot') {
          throw new AssertionError(`expect(received).resolves.${name}()\n\nReceived promise resolved instead of throwing`)
        }
        return syncMatchers(outcome.value, { ...context, negate: context.negate })[name](...args)
      }
      if (outcome.ok) {
        throw new AssertionError(
          `expect(received).rejects.${name}()\n\nReceived promise resolved instead of rejecting`,
          { actual: outcome.value, expected: args[0], matcher: name },
        )
      }
      if (name === 'toThrow') {
        const pass = matchesThrown(outcome.error, args[0])
        ensure('toThrow', { ...context, negate: context.negate }, outcome.error, args[0], pass,
          `Received rejection: ${errorMessage(outcome.error)}`)
        return undefined
      }
      return syncMatchers(outcome.error, { ...context, negate: context.negate })[name](...args)
    }
  }
  Object.defineProperty(list, 'not', {
    enumerable: false,
    get: () => asyncMatchers(promise, { ...context, negate: !context.negate }, mode),
  })
  return list
}

export const expect = (actual) => {
  const context = { negate: false }
  const list = withNot(syncMatchers(actual, context), actual, context)
  Object.defineProperty(list, 'resolves', {
    enumerable: false,
    get: () => asyncMatchers(actual, { negate: false }, 'resolves'),
  })
  Object.defineProperty(list, 'rejects', {
    enumerable: false,
    get: () => asyncMatchers(actual, { negate: false }, 'rejects'),
  })
  return list
}
