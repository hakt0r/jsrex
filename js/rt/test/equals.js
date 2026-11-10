// Deep equality for `toEqual` (loose) and `toStrictEqual`.
//
// Loose mode mirrors Jest: own enumerable keys, `undefined` properties ignored,
// no prototype check. Strict mode adds prototype equality, keeps `undefined`
// keys, distinguishes sparse arrays and compares symbol keys.

const isObject = (value) => value !== null && typeof value === 'object'

const ownKeys = (value, strict) => {
  const keys = Object.keys(value)
  return strict ? [...keys, ...Object.getOwnPropertySymbols(value)] : keys
}

const has = (value, key) => Object.prototype.hasOwnProperty.call(value, key)

const compareEntries = (a, b, strict, seen) => {
  for (const key of ownKeys(a, strict)) {
    if (!strict && a[key] === undefined) continue
    if (!has(b, key)) return false
    if (!compare(a[key], b[key], strict, seen)) return false
  }
  for (const key of ownKeys(b, strict)) {
    if (!strict && b[key] === undefined) continue
    if (!has(a, key)) return false
  }
  return true
}

const compareArrays = (a, b, strict, seen) => {
  if (a.length !== b.length) return false
  if (strict && Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false
  for (let index = 0; index < a.length; index += 1) {
    if (strict && has(a, index) !== has(b, index)) return false
    if (!compare(a[index], b[index], strict, seen)) return false
  }
  return compareEntries(a, b, strict, seen)
}

const compareMaps = (a, b, strict, seen) => {
  if (a.size !== b.size) return false
  for (const [key, value] of a) {
    if (!b.has(key)) return false
    if (!compare(value, b.get(key), strict, seen)) return false
  }
  return true
}

const compareSets = (a, b, strict, seen) => {
  if (a.size !== b.size) return false
  const remaining = [...b]
  for (const value of a) {
    const index = remaining.findIndex((item) => compare(value, item, strict, seen))
    if (index === -1) return false
    remaining.splice(index, 1)
  }
  return true
}

const compareTyped = (a, b) => {
  if (a.constructor !== b.constructor || a.byteLength !== b.byteLength) return false
  const left = new Uint8Array(a.buffer, a.byteOffset, a.byteLength)
  const right = new Uint8Array(b.buffer, b.byteOffset, b.byteLength)
  return left.every((byte, index) => byte === right[index])
}

const compareObjects = (a, b, strict, seen) => {
  if (strict) {
    if (Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false
    if (a.constructor !== b.constructor) return false
  }
  if (a instanceof Date) return a.getTime() === b.getTime()
  if (a instanceof RegExp) return a.source === b.source && a.flags === b.flags
  if (a instanceof Error) {
    return a.name === b.name && a.message === b.message && compareEntries(a, b, strict, seen)
  }
  if (a instanceof Map) return b instanceof Map && compareMaps(a, b, strict, seen)
  if (a instanceof Set) return b instanceof Set && compareSets(a, b, strict, seen)
  if (ArrayBuffer.isView(a) && ArrayBuffer.isView(b)) return compareTyped(a, b)
  if (a instanceof ArrayBuffer && b instanceof ArrayBuffer) {
    return compareTyped(new Uint8Array(a), new Uint8Array(b))
  }
  if (Array.isArray(a) || Array.isArray(b)) {
    return Array.isArray(a) && Array.isArray(b) && compareArrays(a, b, strict, seen)
  }
  return compareEntries(a, b, strict, seen)
}

const compare = (a, b, strict, seen) => {
  if (Object.is(a, b)) return true
  if (!isObject(a) || !isObject(b)) return false
  const previous = seen.get(a)
  if (previous === b) return true
  seen.set(a, b)
  return compareObjects(a, b, strict, seen)
}

export const equals = (a, b, strict = false) => compare(a, b, strict, new Map())
