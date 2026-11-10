// `localStorage` / `sessionStorage`, installed at boot by `engine/boot.rs`
// (inlined into `BOOTSTRAP_JS`).
//
// why: jsrex has no origins and no `location`, so there is exactly one store per
// process. `localStorage` is file-backed (the path is resolved natively by
// `op_web_storage_*`); `sessionStorage` is memory-only. Mutations persist
// synchronously because the spec API is synchronous — a blocking whole-file
// write is acceptable here.
//
// Quota: 5 MiB of serialized data, matching the de-facto per-origin
// `localStorage` budget browsers ship (the Storage Standard leaves the number to
// the UA). `ops/web/storage.rs` carries the same bound as a native backstop.
function installStorage(globalThis) {
  const STORAGE_MAP = Symbol('jsrex.storage.map')
  const STORAGE_SCOPE = Symbol('jsrex.storage.scope')
  const QUOTA_BYTES = 5 * 1024 * 1024
  const encoder = new TextEncoder()

  const as_map = (text) => {
    const data = JSON.parse(text)
    if (data === null || typeof data !== 'object') return new Map()
    return new Map(Object.entries(data))
  }

  const read_map = (scope) => {
    try {
      return as_map(core.op('op_web_storage_load', scope))
    } catch {
      return new Map()
    }
  }

  const serialized = (map) => JSON.stringify(Object.fromEntries(map))

  const persist = (scope, json) => {
    try {
      core.op('op_web_storage_save', scope, json)
      return null
    } catch (error) {
      return error
    }
  }

  const quota_error = (error) =>
    new DOMException(`jsrex: storage write failed (${error.message})`, 'QuotaExceededError')

  const restore = (map, key, previous) => {
    if (previous === null) map.delete(key)
    else map.set(key, previous)
  }

  // Spec: set the value, or throw `QuotaExceededError` if it cannot be stored.
  // We roll the in-memory map back so a failed write leaves no phantom entry.
  const write = (storage, key, value) => {
    const map = storage[STORAGE_MAP]
    const previous = map.has(key) ? map.get(key) : null
    if (previous === value) return
    map.set(key, value)
    const json = serialized(map)
    if (encoder.encode(json).length > QUOTA_BYTES) {
      restore(map, key, previous)
      throw quota_error(new Error(`storage quota of ${QUOTA_BYTES} bytes exceeded`))
    }
    const error = persist(storage[STORAGE_SCOPE], json)
    if (error === null) return
    restore(map, key, previous)
    throw quota_error(error)
  }

  // Named-property access (`storage.foo`, `storage.foo = x`) only kicks in for
  // names that are not interface members, matching the legacy platform-object
  // rules. Symbol access and prototype members pass straight through.
  const named = (target, prop) => typeof prop === 'symbol' || Reflect.has(target, prop)

  const NAMED_PROPERTIES = {
    get: (target, prop, receiver) => {
      if (named(target, prop)) return Reflect.get(target, prop, receiver)
      const map = target[STORAGE_MAP]
      return map.has(prop) ? map.get(prop) : undefined
    },
    set: (target, prop, value) => {
      if (named(target, prop)) return Reflect.set(target, prop, value)
      write(target, prop, String(value))
      return true
    },
    has: (target, prop) => named(target, prop) || target[STORAGE_MAP].has(prop),
    deleteProperty: (target, prop) => {
      if (named(target, prop)) return Reflect.deleteProperty(target, prop)
      target.removeItem(prop)
      return true
    },
    ownKeys: (target) => {
      const keys = Reflect.ownKeys(target)
      for (const key of target[STORAGE_MAP].keys()) if (!keys.includes(key)) keys.push(key)
      return keys
    },
    getOwnPropertyDescriptor: (target, prop) => {
      if (named(target, prop)) return Reflect.getOwnPropertyDescriptor(target, prop)
      const map = target[STORAGE_MAP]
      if (!map.has(prop)) return undefined
      return { value: map.get(prop), writable: true, enumerable: true, configurable: true }
    },
  }

  class Storage {
    constructor(scope, map) {
      this[STORAGE_MAP] = map
      this[STORAGE_SCOPE] = scope
      return new Proxy(this, NAMED_PROPERTIES)
    }

    get length() {
      return this[STORAGE_MAP].size
    }

    key(index) {
      const keys = [...this[STORAGE_MAP].keys()]
      const at = Math.floor(Number(index))
      return at >= 0 && at < keys.length ? keys[at] : null
    }

    getItem(key) {
      const map = this[STORAGE_MAP]
      const name = String(key)
      return map.has(name) ? map.get(name) : null
    }

    setItem(key, value) {
      write(this, String(key), String(value))
    }

    removeItem(key) {
      const map = this[STORAGE_MAP]
      if (!map.delete(String(key))) return
      persist(this[STORAGE_SCOPE], serialized(map))
    }

    clear() {
      const map = this[STORAGE_MAP]
      if (map.size === 0) return
      map.clear()
      persist(this[STORAGE_SCOPE], serialized(map))
    }
  }

  const storage = (scope) => {
    const area = new Storage(scope, read_map(scope))
    Object.defineProperty(globalThis, `${scope}Storage`, { value: area, enumerable: true, configurable: true })
  }

  storage('local')
  storage('session')
}
installStorage(globalThis)
