# `rt:ffi` — `dlopen` bindings

Load a shared library, resolve a symbol with a compact signature, and call it.
JS never sees a raw pointer, only an opaque `Pointer` value.

```js
import { dlopen, pointer, isPointer, parseSignature, formatSignature } from 'rt:ffi'

const libc = await dlopen('libc.so.6')
const strlen = await libc.symbol('strlen', 'i64(str)')
const n = await strlen.call('hello')          // 5n
```

## `dlopen(path)`

Resolves with a library handle:

| Member | Meaning |
| --- | --- |
| `symbol(name, signature)` | Resolve a symbol; returns a callable handle |
| `call(name, ...args)` | Resolve (cached) and call in one step |
| `close()` | `dlclose` the library |

```js
const m = await libc.call('strlen', 'hi')     // 2n
```

## Signatures

`parseSignature('i64(str)')` and `formatSignature(parsed)` convert between the
compact spelling and a structured form.

| Type | Meaning |
| --- | --- |
| `void` | No value |
| `i32`, `u32`, `i64`, `u64` | Integers; `i64`/`u64` arrive as `BigInt` |
| `f32`, `f64` | Floats |
| `str` | A NUL-terminated UTF-8 string |
| `ptr` | An opaque pointer |
| `buf(len)` | A byte buffer of `len` |

```js
const abs = await libc.symbol('abs', 'i32(i32)')
await abs.call(-3)   // 3
```

## `pointer(...)` / `isPointer(value)` / `pointerHandle(value)`

Wrap or test an opaque pointer value. A pointer is passed through the call
boundary as a tagged argument and returned as a `Pointer`, never as a number
that could be corrupted by JS arithmetic.

```js
if (isPointer(value)) use(value)
const raw = pointerHandle(value)   // the opaque handle for a Pointer
```

## Callbacks

A library that wants a function pointer gets one from the pool of trampolines:

```js
import { dlopen, drainCallbacks } from 'rt:ffi'

const lib = await dlopen('libfoo.so.1')
const handler = (...args) => console.log('called', args)
const cb = await lib.callback('void(ptr,i32)', handler)
const watch = await lib.symbol('foo_watch', 'i32(ptr,ptr)')
await watch.call(statePtr, cb)      // C calls `cb(state, n)` whenever it likes
```

- The returned value is a `Pointer`; pass it wherever C expects the callback.
- Deliveries are **recorded**, not re-entrant: the engine holds `OpState` for the
  whole body of an op, so a C call cannot nest back into JS. Handlers run when
  the queue is drained — automatically after any call on a library that
  registered a callback, or explicitly with `drainCallbacks()` once per tick.
- A callback may take at most eight machine-word arguments and **cannot return a
  value** (the trampoline answers 0). Use it for listeners, not for comparators.
- `lib.close()` releases the library's callbacks; `releaseCallback(cb)` retires
  one early.

## Values and errors

- `i64`/`u64` are carried as decimal strings across the bridge and surfaced as
  `BigInt`, so no precision is lost.
- A failed `dlopen` or `symbol` rejects with an `Error`; there is no partial
  handle.
- `close()` invalidates every symbol resolved from that library.

## Memory

Read or write the bytes behind a `Pointer` without exposing an address. The
handle stays opaque and the copy is explicit.

```js
import { readMemory, writeMemory } from 'rt:ffi'

const header = await readMemory(ptr, 16)          // Uint8Array
await writeMemory(ptr, new Uint8Array([1, 2, 3]))
```

`readMemory(ptr, length)` accepts `0..64 MiB` and rejects a null handle.
`writeMemory(ptr, bytes)` accepts a `Uint8Array`, any `ArrayBufferView`, or an
`ArrayBuffer`. `MEMORY_OPS` is the frozen op-name map (`op_ffi_read`,
`op_ffi_write`), exported for tests.

## Direct pointers

Some libraries hand out entry points that have no `dlsym` name (Vulkan's
`vkGetDeviceProcAddr` is the canonical case). `callPointer(libId, ptr,
 signature, args)` calls one directly; `libId` keeps the owning library loaded
while the call runs.

```js
import { callPointer } from 'rt:ffi'

const result = await callPointer(lib.id, proc, 'i32(ptr,i32)', [state, 7])
```

## Notes

- `OPS` is the frozen op-name map (`op_ffi_*`), exported for tests.
- The native side is `rt-ffi` (`op_ffi_*`). The JS layer only names and shapes
  the wire format.
- This is a trusted-code runtime. FFI is not a sandbox boundary.
- Calling a symbol whose signature does not match the C definition is undefined
  behaviour. Write the signature carefully.
