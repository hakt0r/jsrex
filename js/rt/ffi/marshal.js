// rt:ffi marshal — encoding arguments and decoding results across the op wire.

import { formatSignature } from './signature.js'
import { isPointer, pointer, pointerHandle } from './pointer.js'

const I32_MIN = -2147483648
const I32_MAX = 2147483647
const I64_MIN = -(2n ** 63n)
const I64_MAX = 2n ** 63n - 1n

export function encodeArgs(args, signature) {
  if (args.length !== signature.args.length) {
    throw new RangeError(
      `arity mismatch for ${formatSignature(signature)}: expected ${signature.args.length}, got ${args.length}`,
    )
  }
  const out = new Array(args.length)
  for (let i = 0; i < args.length; i++) {
    out[i] = encodeArg(args[i], signature.args[i], i)
  }
  return out
}

export function decodeValue(out, ret) {
  const v = typeof out === 'string' ? JSON.parse(out) : out
  if (v === null || typeof v !== 'object' || typeof v.t !== 'string') {
    throw new Error(`malformed FFI return from core.op: ${JSON.stringify(out)}`)
  }
  if (v.t !== 'void' && v.t !== ret) {
    throw new Error(`FFI return type mismatch: signature says ${ret}, runtime returned ${v.t}`)
  }
  return decodeTagged(v)
}

/** Decode one `{t,v}` value from a callback record (no expected type). */
export function decodeTagged(v) {
  switch (v.t) {
    case 'i32':
      return v.v
    case 'i64':
      return BigInt(v.v)
    case 'ptr':
      return pointer(v.v)
    case 'void':
      return undefined
    default:
      throw new Error(`unknown FFI return tag ${JSON.stringify(v.t)}`)
  }
}

function encodeArg(value, type, index) {
  switch (type) {
    case 'i32':
      return { t: 'i32', v: toI32(value, index) }
    case 'i64':
      return { t: 'i64', v: toI64(value, index) }
    case 'str':
      if (typeof value !== 'string') {
        throw new TypeError(`argument ${index}: expected a string, got ${describe(value)}`)
      }
      return { t: 'str', v: value }
    case 'ptr':
      if (!isPointer(value)) {
        throw new TypeError(`argument ${index}: expected an FFI pointer, got ${describe(value)}`)
      }
      return { t: 'ptr', v: pointerHandle(value) }
    default:
      throw new TypeError(`argument ${index}: unsupported type ${JSON.stringify(type)}`)
  }
}

function toI32(value, index) {
  if (typeof value !== 'number' || !Number.isInteger(value)) {
    throw new TypeError(`argument ${index}: expected an i32 integer, got ${describe(value)}`)
  }
  if (value < I32_MIN || value > I32_MAX) {
    throw new RangeError(`argument ${index}: ${value} does not fit in i32`)
  }
  return value
}

// Returns the exact decimal string; the wire carries i64 as a string so nothing
// is lost between a JS bigint and the native 64-bit value.
function toI64(value, index) {
  let big
  if (typeof value === 'bigint') {
    big = value
  } else if (typeof value === 'number' && Number.isSafeInteger(value)) {
    big = BigInt(value)
  } else if (typeof value === 'string' && /^-?\d+$/.test(value.trim())) {
    big = BigInt(value.trim())
  } else {
    throw new TypeError(
      `argument ${index}: expected a 64-bit integer (bigint, safe integer, or decimal string), got ${describe(value)}`,
    )
  }
  if (big < I64_MIN || big > I64_MAX) {
    throw new RangeError(`argument ${index}: ${big} does not fit in i64`)
  }
  return big.toString()
}

function describe(value) {
  if (value === null) return 'null'
  if (typeof value === 'bigint') return `${value}n`
  if (typeof value === 'object') return value.constructor?.name ?? 'object'
  return typeof value
}
