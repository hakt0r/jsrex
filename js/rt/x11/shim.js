import { dlopen, readMemory } from 'rt:ffi'

const MAX_CSTRING = 4096

// A library passed by path must export this neutral syscall surface; an
// injected shim object already satisfies the same method names.
const SYMBOLS = Object.freeze({
  alloc: ['x11_alloc', 'ptr(i64)'],
  free: ['x11_free', 'void(ptr)'],
  close: ['x11_close', 'i32(i32)'],
  connect_unix: ['x11_connect_unix', 'i32(str)'],
  set_timeout: ['x11_set_timeout', 'i32(i32, i32)'],
  recv: ['x11_recv', 'i64(i32, ptr, i64)'],
  send: ['x11_send', 'i64(i32, ptr, i64)'],
  poll: ['x11_poll', 'i32(ptr, i64, i32)'],
  ptr_offset: ['x11_ptr_offset', 'ptr(ptr, i64)'],
  errno: ['x11_errno', 'i32()'],
  strerror: ['x11_strerror', 'ptr(i32)'],
})

const to_i64 = (value) => (typeof value === 'bigint' ? value : BigInt(Math.trunc(value)))
const as_number = (value) => Number(value)

const cstring = async (ptr) => {
  const bytes = await readMemory(ptr, MAX_CSTRING)
  const end = bytes.indexOf(0)
  return new TextDecoder().decode(end < 0 ? bytes : bytes.subarray(0, end))
}

const bind = (lib, [key, [name, signature]]) =>
  lib.symbol(name, signature).then((symbol) => [key, symbol])

const wrapper = (call) => ({
  alloc: (n) => call.alloc(to_i64(n)),
  free: (ptr) => call.free(ptr),
  close: (fd) => call.close(fd),
  connect_unix: (path) => call.connect_unix(path),
  set_timeout: (fd, milliseconds) => call.set_timeout(fd, milliseconds),
  recv: async (fd, ptr, n) => as_number(await call.recv(fd, ptr, to_i64(n))),
  send: async (fd, ptr, n) => as_number(await call.send(fd, ptr, to_i64(n))),
  poll: (fds, nfds, timeout) => call.poll(fds, to_i64(nfds), timeout),
  ptr_offset: (ptr, offset) => call.ptr_offset(ptr, to_i64(offset)),
  errno: () => call.errno(),
  strerror: async (err) => cstring(await call.strerror(err)),
})

const open_library = async (path) => {
  const lib = await dlopen(path)
  const entries = await Promise.all(Object.entries(SYMBOLS).map((entry) => bind(lib, entry)))
  const call = Object.fromEntries(entries.map(([key, symbol]) => [key, (...args) => symbol.call(...args)]))
  return wrapper(call)
}

export const resolve_shim = (shim) => {
  if (shim === null || shim === undefined) return Promise.resolve(null)
  return typeof shim === 'string' ? open_library(shim) : Promise.resolve(shim)
}
