// rt:ffi signature — parsing and formatting the compact type signature.

/** Every type accepted in a signature, mapped to where it may appear. */
const ARG_TYPES = Object.freeze(['i32', 'i64', 'str', 'ptr'])
const RET_TYPES = Object.freeze(['i32', 'i64', 'str', 'ptr', 'void'])
const MAX_ARGS = 12

/**
 * Parse a signature into `{ ret, args }`.
 *
 * Accepts the compact string form `"i64(str)"` or an object `{ args, ret }`.
 * Both are validated here, so a bad signature fails in JS before any op runs.
 */
export function parseSignature(signature) {
  if (typeof signature === 'string') {
    const m = /^\s*([a-z0-9]+)\s*\(\s*([^)]*)\s*\)\s*$/.exec(signature)
    if (!m) {
      throw new TypeError(
        `invalid FFI signature ${JSON.stringify(signature)}; expected e.g. "i64(str)"`,
      )
    }
    const args = m[2].length === 0 ? [] : m[2].split(',').map((t) => t.trim())
    return validateSignature(m[1], args)
  }
  if (signature !== null && typeof signature === 'object') {
    const args = signature.args ?? []
    if (!Array.isArray(args)) {
      throw new TypeError('signature.args must be an array of type strings')
    }
    return validateSignature(signature.ret ?? 'void', args)
  }
  throw new TypeError('signature must be a string like "i64(str)" or an object { args, ret }')
}

/** Format `{ ret, args }` back into the compact signature string. */
export function formatSignature(signature) {
  return `${signature.ret}(${signature.args.join(', ')})`
}

function validateSignature(ret, args) {
  const r = requireType(ret, RET_TYPES, 'return')
  if (r === 'str') {
    throw new TypeError('a `str` return is unsupported: the string length is unknown')
  }
  if (args.length > MAX_ARGS) {
    throw new RangeError(`too many arguments: ${args.length} (the maximum is ${MAX_ARGS})`)
  }
  const parsed = args.map((t) => requireType(t, ARG_TYPES, 'argument'))
  return Object.freeze({ ret: r, args: Object.freeze(parsed) })
}

function requireType(t, allowed, position) {
  if (typeof t !== 'string' || !allowed.includes(t)) {
    throw new TypeError(
      `unknown ${position} type ${JSON.stringify(t)} (expected one of ${allowed.join(', ')})`,
    )
  }
  return t
}
