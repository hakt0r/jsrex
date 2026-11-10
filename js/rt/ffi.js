// rt:ffi — dlopen FFI (Track I). contracts.md §2 (op_ffi_*) and §3.
//
//   import { dlopen } from 'rt:ffi'
//
//   const libc = await dlopen('libc.so.6')
//   const strlen = await libc.symbol('strlen', 'i64(str)')
//   const n = await strlen.call('hello')       // 5n
//
//   // The library object also calls a resolved symbol directly:
//   const m = await libc.call('strlen', 'hi')  // 2n
//
// This module is plain JS: no TypeScript, no build step, no Node. The only
// bridge to native code is `core.op(name, ...args)`, exactly as the contract
// requires; JS never sees a raw pointer, only an opaque handle wrapped in a
// `Pointer` value (see `pointer`/`isPointer` below).
//
// Wire format (mirrors `rt-ffi`'s `ops` module docs; `rt-core` implements it):
//
//   op_ffi_dlopen(path: string)                        -> number  // library id
//   op_ffi_symbol(lib: number, name: string, sig: str) -> number  // symbol id
//   op_ffi_call(sym: number, args_json: string)        -> string  // JSON value
//   op_ffi_close(lib: number)                          -> void
//
// `sig` is the compact spelling, e.g. "i64(str)". `args_json` is a JSON array of
// tagged arguments:  [{"t":"i32","v":1},{"t":"str","v":"hi"},{"t":"ptr","v":7}]
// An `i64` value is carried as a decimal *string* so it survives the round trip
// without the precision loss a JS number would incur. The call result is a JSON
// object of the same shape: {"t":"i64","v":"5"}, {"t":"ptr","v":7}, {"t":"void"}.
//
// The loader maps `rt:ffi` to this file (rt-core::module_path); the surface is
// split by concern under `js/rt/ffi/`, and this file is the barrel that pins the
// `rt:ffi` export name-set.

import { callPointer, dlopen, drainCallbacks, OPS, releaseCallback } from './ffi/library.js'
import { isPointer, pointer, pointerHandle } from './ffi/pointer.js'
import { OPS as MEMORY_OPS, readMemory, writeMemory } from './ffi/memory.js'
import { formatSignature, parseSignature } from './ffi/signature.js'

export {
  callPointer,
  dlopen,
  drainCallbacks,
  formatSignature,
  isPointer,
  MEMORY_OPS,
  OPS,
  parseSignature,
  pointer,
  pointerHandle,
  readMemory,
  releaseCallback,
  writeMemory,
}
