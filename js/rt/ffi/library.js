// rt:ffi library — opening a shared object and resolving/calling its symbols.

import { decodeTagged, decodeValue, encodeArgs } from './marshal.js'
import { isPointer, pointer, pointerHandle } from './pointer.js'
import { formatSignature, parseSignature } from './signature.js'

/** The `op_ffi_*` names owned by Track I, matching `rt_ffi::ops`. */
export const OPS = Object.freeze({
  dlopen: 'op_ffi_dlopen',
  symbol: 'op_ffi_symbol',
  call: 'op_ffi_call',
  close: 'op_ffi_close',
  callPtr: 'op_ffi_call_ptr',
  callback: 'op_ffi_callback',
  drainCallbacks: 'op_ffi_drain_callbacks',
  releaseCallback: 'op_ffi_release_callback',
})

const SYMBOL = Symbol('rt:ffi.symbol')

const noop = () => {}

const handlers = new Map()

/**
 * Deliver every callback the native side recorded since the last drain.
 *
 * A callback cannot re-enter the engine from inside a native call, so a
 * trampoline records its arguments and this drains them. Call it once per tick;
 * a symbol call on a library that registered a callback drains automatically.
 */
export async function drainCallbacks() {
  if (handlers.size === 0) return 0
  const raw = await core.op(OPS.drainCallbacks)
  const calls = JSON.parse(raw)
  let delivered = 0
  for (const call of calls) {
    const handler = handlers.get(String(call.cb))
    if (handler === undefined) continue
    handler(...call.args.map(decodeTagged))
    delivered++
  }
  return delivered
}

export async function releaseCallback(callback) {
  if (!isPointer(callback) || pointerHandle(callback) === 0) {
    throw new TypeError('releaseCallback: expected a callback pointer')
  }
  const key = String(pointerHandle(callback))
  handlers.delete(key)
  await core.op(OPS.releaseCallback, BigInt(pointerHandle(callback)))
}

export async function dlopen(path) {
  if (typeof path !== 'string' || path.length === 0) {
    throw new TypeError('dlopen(path): path must be a non-empty string')
  }
  const id = await core.op(OPS.dlopen, path)
  return makeLibrary(id)
}

function makeLibrary(id) {
  let closed = false
  let registered = 0
  const resolved = new Map() // name -> symbol object
  const owned = [] // callback handles this library must release

  const drain = async () => {
    if (registered > 0) await drainCallbacks()
  }

  return {
    id,
    get closed() {
      return closed
    },

    async symbol(name, signature) {
      if (closed) throw new Error(`library #${id} is closed`)
      if (typeof name !== 'string' || name.length === 0) {
        throw new TypeError('symbol(name, signature): name must be a non-empty string')
      }
      const sig = parseSignature(signature)
      const symId = await core.op(OPS.symbol, id, name, formatSignature(sig))
      const sym = makeSymbol(symId, name, sig, drain)
      resolved.set(name, sym)
      return sym
    },

    async callback(signature, handler) {
      if (closed) throw new Error(`library #${id} is closed`)
      if (typeof handler !== 'function') {
        throw new TypeError('callback(signature, handler): handler must be a function')
      }
      const sig = parseSignature(signature)
      const raw = await core.op(OPS.callback, formatSignature(sig))
      const handle = Number(raw)
      handlers.set(String(handle), handler)
      owned.push(handle)
      registered++
      return pointer(handle)
    },

    async call(target, ...args) {
      return resolveSymbol(target, resolved, id).call(...args)
    },

    async close() {
      if (closed) return
      closed = true
      for (const handle of owned) {
        handlers.delete(String(handle))
        await Promise.resolve(core.op(OPS.releaseCallback, BigInt(handle))).catch(noop)
      }
      owned.length = 0
      registered = 0
      await core.op(OPS.close, id)
    },
  }
}

function makeSymbol(id, name, signature, drain) {
  const sym = {
    id,
    name,
    signature,
    call: (...args) => invoke(id, signature, args, drain),
  }
  Object.defineProperty(sym, SYMBOL, { value: true })
  return Object.freeze(sym)
}

function isSymbol(value) {
  return typeof value === 'object' && value !== null && value[SYMBOL] === true
}

function resolveSymbol(target, resolved, libId) {
  if (isSymbol(target)) return target
  if (typeof target === 'string') {
    const sym = resolved.get(target)
    if (!sym) {
      throw new Error(
        `no symbol named ${JSON.stringify(target)} resolved in library #${libId}; ` +
          `call symbol(${JSON.stringify(target)}, signature) first`,
      )
    }
    return sym
  }
  throw new TypeError('call(target, ...args): target must be a symbol object or a resolved symbol name')
}

async function invoke(id, signature, args, drain) {
  const encoded = encodeArgs(args, signature)
  const out = await core.op(OPS.call, id, JSON.stringify(encoded))
  await drain()
  return decodeValue(out, signature.ret)
}

/**
 * Call a code address returned by a library function.
 *
 * Vulkan device entry points come from `vkGetDeviceProcAddr`; they have no
 * `dlsym` name. `libId` keeps the owning object loaded, `ptr` is the opaque
 * address handle, and `signature` is the parsed signature.
 */
export async function callPointer(libId, ptr, signature, args) {
  if (!isPointer(ptr) || pointerHandle(ptr) === 0) throw new TypeError('callPointer: expected a live pointer')
  const sig = typeof signature === 'string' ? parseSignature(signature) : signature
  const encoded = encodeArgs(args, sig)
  const out = await core.op(
    OPS.callPtr,
    libId,
    BigInt(pointerHandle(ptr)),
    formatSignature(sig),
    JSON.stringify(encoded),
  )
  return decodeValue(out, sig.ret)
}
