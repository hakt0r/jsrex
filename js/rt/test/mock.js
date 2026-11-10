// AAA spies and runtime-level module mocking.
//
// `mock.module()` cannot run after the test's graph is linked, so the runtime
// lifts calls into a prelude and runs every factory before the test module is
// evaluated. This module owns the JS half of that handshake: the namespace
// cache the proxy modules read, and the `op_test_*` calls the loader relies on.

const MOCK = Symbol('jsrex.mock')

let order = 0
const spies = new Set()

const op = (name, ...args) => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(`${name} needs the jsrex runtime`)
  }
  return core.op(name, ...args)
}

const addOnce = (state, value) => {
  state.once.push(value)
}

const makeMock = (implementation) => {
  const state = {
    calls: [],
    results: [],
    instances: [],
    invocationCallOrder: [],
    once: [],
    implementation,
    name: 'fn()',
  }

  const mockFn = function (...args) {
    state.calls.push(args)
    state.instances.push(this)
    order += 1
    state.invocationCallOrder.push(order)
    const active = state.once.length > 0 ? state.once.shift() : state.implementation
    if (typeof active !== 'function') {
      state.results.push({ type: 'return', value: undefined })
      return undefined
    }
    try {
      const value = active.apply(this, args)
      state.results.push({ type: 'return', value })
      return value
    } catch (error) {
      state.results.push({ type: 'throw', value: error })
      throw error
    }
  }

  Object.defineProperty(mockFn, MOCK, { value: state })
  mockFn.mock = state
  mockFn._isMockFunction = true

  mockFn.mockImplementation = (next) => {
    state.implementation = next
    return mockFn
  }
  mockFn.mockImplementationOnce = (next) => {
    addOnce(state, next)
    return mockFn
  }
  mockFn.mockReturnValue = (value) => mockFn.mockImplementation(() => value)
  mockFn.mockReturnValueOnce = (value) => mockFn.mockImplementationOnce(() => value)
  mockFn.mockResolvedValue = (value) => mockFn.mockImplementation(() => Promise.resolve(value))
  mockFn.mockResolvedValueOnce = (value) =>
    mockFn.mockImplementationOnce(() => Promise.resolve(value))
  mockFn.mockRejectedValue = (value) => mockFn.mockImplementation(() => Promise.reject(value))
  mockFn.mockRejectedValueOnce = (value) =>
    mockFn.mockImplementationOnce(() => Promise.reject(value))
  mockFn.mockClear = () => {
    state.calls.length = 0
    state.results.length = 0
    state.instances.length = 0
    state.invocationCallOrder.length = 0
    return mockFn
  }
  mockFn.mockReset = () => {
    mockFn.mockClear()
    state.once.length = 0
    state.implementation = undefined
    return mockFn
  }
  mockFn.mockRestore = () => mockFn.mockReset()
  mockFn.getMockName = () => state.name
  mockFn.mockName = (name) => {
    state.name = name
    return mockFn
  }

  return mockFn
}

export const fn = (implementation) => makeMock(implementation)

const restore = (spy) => {
  spy.mockRestore()
  spies.delete(spy)
}

export const spyOn = (object, key) => {
  const descriptor = Object.getOwnPropertyDescriptor(object, key)
  if (!descriptor) {
    throw new Error(`cannot spyOn ${String(key)}: the property does not exist`)
  }
  if (descriptor.configurable === false) {
    throw new Error(`cannot spyOn ${String(key)}: the property is not configurable`)
  }
  if (descriptor.get) {
    const spy = makeMock(() => descriptor.get.call(object))
    Object.defineProperty(object, key, { ...descriptor, get: spy })
    spy.mockRestore = () => {
      Object.defineProperty(object, key, descriptor)
      spy.mockReset()
    }
    spies.add(spy)
    return spy
  }
  const original = object[key]
  const spy = makeMock(function (...args) {
    return typeof original === 'function' ? original.apply(this, args) : original
  })
  Object.defineProperty(object, key, { ...descriptor, value: spy })
  spy.mockRestore = () => {
    Object.defineProperty(object, key, descriptor)
    spy.mockReset()
  }
  spies.add(spy)
  return spy
}

export const mockState = (value) => value?.[MOCK]

const modules = new Map()
let base = ''
let finalized = false

const resolve = (specifier) => {
  if (!base) throw new Error('mock.module() ran before the test runner started')
  return op('op_test_resolve', specifier, base)
}

const originOf = (url) => op('op_test_mock_origin', url)

const factoryError = (specifier) => (error) => {
  const detail = error instanceof Error ? error.message : String(error)
  const wrapped = new Error(`mock.module(${JSON.stringify(specifier)}) factory failed: ${detail}`)
  wrapped.cause = error
  throw wrapped
}

const validate = (specifier, value) => {
  if (value !== null && (typeof value === 'object' || typeof value === 'function')) return value
  throw new Error(`mock.module(${JSON.stringify(specifier)}) must return an object of exports`)
}

const install = async (entry) => {
  const actual = { promise: null }
  const importOriginal = () => {
    actual.promise ??= import(originOf(entry.url))
    return actual.promise
  }
  const value = await Promise.resolve(entry.factory(importOriginal)).catch(
    factoryError(entry.specifier),
  )
  const namespace = validate(entry.specifier, value)
  entry.namespace = namespace
  op('op_test_mock_register', entry.url, [...new Set(Object.keys(namespace))])
  return namespace
}

const installSync = (entry) => {
  const importOriginal = () => import(originOf(entry.url))
  const value = entry.factory(importOriginal)
  if (value && typeof value.then === 'function') {
    throw new Error(
      `mock.module(${JSON.stringify(entry.specifier)}) must be declared at the top level: ` +
        'asynchronous factories cannot be installed during a running test',
    )
  }
  const namespace = validate(entry.specifier, value)
  entry.namespace = namespace
  op('op_test_mock_register', entry.url, [...new Set(Object.keys(namespace))])
}

export const mock = {
  fn,
  spyOn,
  module(specifier, factory) {
    const url = resolve(specifier)
    if (modules.has(url)) return undefined
    const entry = { specifier, url, factory, namespace: null }
    modules.set(url, entry)
    if (finalized) installSync(entry)
    return undefined
  },
  async importActual(specifier) {
    return import(originOf(resolve(specifier)))
  },
  clearAllMocks() {
    for (const spy of spies) spy.mockClear()
  },
  resetAllMocks() {
    for (const spy of spies) spy.mockReset()
  },
  restoreAllMocks() {
    for (const spy of spies) restore(spy)
  },
  __setBase(url) {
    base = url
  },
  async __finalize() {
    finalized = true
    for (const entry of modules.values()) await install(entry)
  },
  __namespace(url) {
    const entry = modules.get(url)
    if (!entry || !entry.namespace) {
      throw new Error(`no mock namespace registered for ${url}`)
    }
    return entry.namespace
  },
}
