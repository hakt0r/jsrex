// Smoke test for FFI callbacks: JS registers a handler, hands the pointer to
// native code, and delivers what the native side recorded.
//
// The Rust side is exercised against real libc by `cargo test -p rt-ffi`; this
// process installs a fake `globalThis.core` that speaks the documented wire.

import { test, assert } from 'test:runner';

let nextHandle = 40;
const queues = new Map();

globalThis.core = {
  async op(name, ...args) {
    switch (name) {
      case 'op_ffi_dlopen':
        return 1;
      case 'op_ffi_callback': {
        const handle = nextHandle++;
        queues.set(handle, []);
        return String(handle);
      }
      case 'op_ffi_drain_callbacks': {
        const calls = [];
        for (const [handle, list] of queues) {
          for (const values of list) calls.push({ cb: handle, args: values });
          list.length = 0;
        }
        return JSON.stringify(calls);
      }
      case 'op_ffi_release_callback':
        queues.delete(Number(args[0]));
        return undefined;
      case 'op_ffi_close':
        return undefined;
      default:
        throw new Error(`unexpected op ${name}`);
    }
  },
};

const { dlopen, drainCallbacks, isPointer, pointerHandle } = await import('../rt/ffi.js');

await test('a callback is a pointer the native side can call', async () => {
  const lib = await dlopen('libtest.so');
  const callback = await lib.callback('void(ptr,i32)', () => {});
  assert.ok(isPointer(callback));
  assert.ok(queues.has(pointerHandle(callback)));
  await lib.close();
});

await test('recorded calls reach the handler with decoded arguments', async () => {
  const lib = await dlopen('libtest.so');
  const seen = [];
  const callback = await lib.callback('void(ptr,i32)', (...args) => seen.push(args));
  const handle = pointerHandle(callback);
  queues.get(handle).push([
    { t: 'ptr', v: 7 },
    { t: 'i32', v: 3 },
  ]);
  assert.equal(await drainCallbacks(), 1);
  assert.equal(seen.length, 1);
  assert.ok(isPointer(seen[0][0]));
  assert.equal(seen[0][1], 3);
  await lib.close();
});

await test('closing the library retires its callbacks', async () => {
  const lib = await dlopen('libtest.so');
  const callback = await lib.callback('void()', () => {});
  await lib.close();
  assert.equal(queues.has(pointerHandle(callback)), false);
  assert.equal(await drainCallbacks(), 0);
});
