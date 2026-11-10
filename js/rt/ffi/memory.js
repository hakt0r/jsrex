// rt:ffi memory — read and write the memory behind an opaque pointer handle.
//
//   const bytes = await readMemory(ptr, 16)
//   await writeMemory(ptr, new Uint8Array([1, 2, 3, 4]))
//
// The handle stays opaque; JS never sees an address. The copy is explicit and
// named, and both ops reject the null handle.

import { isPointer, pointerHandle } from './pointer.js'

export const OPS = Object.freeze({
  read: 'op_ffi_read',
  write: 'op_ffi_write',
})

const as_bytes = (value) => {
  if (value instanceof Uint8Array) return value
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  throw new TypeError('writeMemory(ptr, bytes): bytes must be a Uint8Array or ArrayBufferView')
}

export async function readMemory(ptr, length) {
  if (!isPointer(ptr)) throw new TypeError('readMemory(ptr, length): ptr must be an FFI pointer')
  if (!Number.isInteger(length) || length < 0 || length > 64 * 1024 * 1024) {
    throw new RangeError(`readMemory: length must be 0..64 MiB, got ${String(length)}`)
  }
  return core.op(OPS.read, BigInt(pointerHandle(ptr)), length)
}

export async function writeMemory(ptr, bytes) {
  if (!isPointer(ptr)) throw new TypeError('writeMemory(ptr, bytes): ptr must be an FFI pointer')
  await core.op(OPS.write, BigInt(pointerHandle(ptr)), as_bytes(bytes))
}
