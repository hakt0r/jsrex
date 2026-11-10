// rt:ffi pointer — the opaque pointer brand and its accessors.

// Opaque pointer branding. A `Pointer` is a frozen object carrying a numeric
// handle; it exposes no address and cannot be dereferenced from JS.
const POINTER = Symbol('rt:ffi.pointer')

/**
 * Wrap an opaque native pointer handle. Handles come from a `ptr` return; JS
 * passes them back by handing the same `Pointer` to a `ptr` argument.
 */
export function pointer(handle) {
  if (typeof handle !== 'number' || !Number.isInteger(handle) || handle < 0) {
    throw new TypeError(`pointer(handle): handle must be a non-negative integer, got ${String(handle)}`)
  }
  return Object.freeze({
    [POINTER]: handle,
    toString: () => `[FFI pointer #${handle}]`,
  })
}

/** Whether `value` is an opaque FFI pointer produced by this module. */
export function isPointer(value) {
  return typeof value === 'object' && value !== null && POINTER in value
}

/** The opaque handle behind a `Pointer`, or `undefined` if it is not one. */
export function pointerHandle(value) {
  return isPointer(value) ? value[POINTER] : undefined
}
