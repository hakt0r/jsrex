// Smoke test for Track I's JS surface (rt:ffi).
//
// This process cannot actually `dlopen`, so the test installs a fake
// `globalThis.core` whose `op` implements the documented `op_ffi_*` wire format,
// then imports the real `ffi.js` and checks that it marshals signatures and
// arguments correctly and decodes results. The Rust side (rt-ffi) is exercised
// against real libc by `cargo test -p rt-ffi`; this file is about the JS surface
// alone.
//
// Run: jsrex test js/test/ffi.smoke.js

import { test, assert } from 'test:runner'

// --- a fake native side, faithful to the documented wire format -------------

const LIB_ID = 1;
const SID = { strlen: 10, getpid: 11, malloc: 12, free: 13, abs: 14 };
const seen = []; // records op calls so we can assert the wire, not just results

globalThis.core = {
  async op(name, ...args) {
    seen.push([name, ...args]);
    switch (name) {
      case 'op_ffi_dlopen': {
        const [path] = args;
        if (path !== 'libc.so.6') {
          throw new Error(`cannot open shared object ${JSON.stringify(path)}: no such file or directory`);
        }
        return LIB_ID;
      }
      case 'op_ffi_symbol': {
        const [lib, symbol, signature] = args;
        assert.equal(lib, LIB_ID, 'symbol must be resolved in the opened library');
        const byName = {
          strlen: 'i64(str)',
          getpid: 'i32()',
          malloc: 'ptr(i64)',
          free: 'void(ptr)',
          abs: 'i32(i32)',
        };
        if (!(symbol in byName)) {
          throw new Error(`cannot resolve symbol ${JSON.stringify(symbol)}`);
        }
        assert.equal(signature, byName[symbol], 'the compact signature must reach the op verbatim');
        return SID[symbol];
      }
      case 'op_ffi_call': {
        const [sym, argsJson] = args;
        const a = JSON.parse(argsJson);
        switch (sym) {
          case SID.strlen:
            assert.deepEqual(a, [{ t: 'str', v: 'hello' }]);
            return JSON.stringify({ t: 'i64', v: '5' });
          case SID.getpid:
            assert.deepEqual(a, []);
            return JSON.stringify({ t: 'i32', v: 4242 });
          case SID.malloc:
            assert.equal(a[0].t, 'i64');
            return JSON.stringify({ t: 'ptr', v: 7 });
          case SID.free:
            assert.equal(a[0].t, 'ptr');
            assert.equal(a[0].v, 7, 'the opaque handle, not an address, must be sent');
            return JSON.stringify({ t: 'void' });
          case SID.abs:
            assert.equal(a[0].t, 'i32');
            return JSON.stringify({ t: 'i32', v: Math.abs(a[0].v) });
          default:
            throw new Error(`unknown symbol handle ${sym}`);
        }
      }
      case 'op_ffi_close':
        return undefined;
      default:
        throw new Error(`unexpected op ${name}`);
    }
  },
};

const { dlopen, isPointer, pointer, pointerHandle, parseSignature, formatSignature } = await import(
  '../rt/ffi.js'
);



// --- tests ------------------------------------------------------------------

test('signature helpers parse, format and reject', () => {
  assert.deepEqual(parseSignature('i64(str)'), { ret: 'i64', args: ['str'] });
  assert.deepEqual(parseSignature({ ret: 'void', args: ['ptr', 'i32'] }), {
    ret: 'void',
    args: ['ptr', 'i32'],
  });
  assert.equal(formatSignature(parseSignature(' i64 ( str , i32 ) ')), 'i64(str, i32)');
  assert.throws(() => parseSignature('str()'), /`str` return is unsupported/);
  assert.throws(() => parseSignature('i32(void)'), /unknown argument type/);
  assert.throws(() => parseSignature('nonsense'), /invalid FFI signature/);
});

test('dlopen returns an object exposing symbol and call', async () => {
  const lib = await dlopen('libc.so.6');
  assert.equal(typeof lib.symbol, 'function');
  assert.equal(typeof lib.call, 'function');
  assert.equal(typeof lib.close, 'function');
  assert.equal(lib.id, LIB_ID);
  assert.equal(lib.closed, false);
});

test('strlen marshals a C string and decodes an i64', async () => {
  const lib = await dlopen('libc.so.6');
  const strlen = await lib.symbol('strlen', 'i64(str)');
  assert.equal(strlen.name, 'strlen');
  assert.deepEqual(strlen.signature, { ret: 'i64', args: ['str'] });
  assert.equal(await strlen.call('hello'), 5n, 'i64 results are bigint');
});

test('the library call() reaches a resolved symbol by name', async () => {
  const lib = await dlopen('libc.so.6');
  await lib.symbol('strlen', 'i64(str)');
  assert.equal(await lib.call('strlen', 'hello'), 5n);
  await assert.rejects(() => lib.call('nope', 'x'), /no symbol named "nope"/);
});

test('i32 results are plain numbers', async () => {
  const lib = await dlopen('libc.so.6');
  const getpid = await lib.symbol('getpid', 'i32()');
  assert.equal(await getpid.call(), 4242);
});

test('ptr results are opaque handles, never addresses', async () => {
  const lib = await dlopen('libc.so.6');
  const malloc = await lib.symbol('malloc', 'ptr(i64)');
  const free = await lib.symbol('free', 'void(ptr)');

  const p = await malloc.call(32n);
  assert.ok(isPointer(p), 'a ptr result must be an opaque Pointer');
  assert.equal(pointerHandle(p), 7);
  assert.equal(`${p}`, '[FFI pointer #7]');

  // Round-trip: the same pointer goes back as a ptr argument; free() returns void.
  assert.equal(await free.call(p), undefined);
});

test('manual pointers let JS pass NULL and reject junk', async () => {
  assert.equal(pointerHandle(pointer(0)), 0);
  assert.throws(() => pointer(-1), /non-negative integer/);
  assert.throws(() => pointer(1.5), /non-negative integer/);
});

test('arity is checked in JS before any op runs', async () => {
  const lib = await dlopen('libc.so.6');
  const strlen = await lib.symbol('strlen', 'i64(str)');
  await assert.rejects(() => strlen.call(), /arity mismatch/);
  await assert.rejects(() => strlen.call('a', 'b'), /arity mismatch/);
});

test('argument types are checked in JS before any op runs', async () => {
  const lib = await dlopen('libc.so.6');
  const strlen = await lib.symbol('strlen', 'i64(str)');
  await assert.rejects(() => strlen.call(42), /expected a string/);

  const getpid = await lib.symbol('getpid', 'i32()');
  assert.equal(await getpid.call(), 4242, 'no-arg call still works');
});

test('i64 accepts bigint, safe number and decimal string, and range-checks', async () => {
  const lib = await dlopen('libc.so.6');
  const malloc = await lib.symbol('malloc', 'ptr(i64)');
  assert.ok(isPointer(await malloc.call(16)));
  assert.ok(isPointer(await malloc.call(16n)));
  assert.ok(isPointer(await malloc.call('16')));
  await assert.rejects(() => malloc.call(2n ** 64n), /does not fit in i64/);
  await assert.rejects(() => malloc.call(1.5), /expected a 64-bit integer/);
});

test('i32 arguments marshal and range-check', async () => {
  const lib = await dlopen('libc.so.6');
  const abs = await lib.symbol('abs', 'i32(i32)');
  assert.equal(await abs.call(-5), 5);
  assert.equal(await abs.call(7), 7);
  await assert.rejects(() => abs.call(2 ** 31), /does not fit in i32/);
  await assert.rejects(() => abs.call(1.5), /expected an i32 integer/);
  await assert.rejects(() => abs.call(1n), /expected an i32 integer/);
});

test('a bad path rejects with a clear error', async () => {
  await assert.rejects(() => dlopen('libnope.so.1'), /cannot open shared object "libnope.so.1"/);
  await assert.rejects(() => dlopen(''), /non-empty string/);
});

test('a bad symbol rejects with a clear error', async () => {
  const lib = await dlopen('libc.so.6');
  await assert.rejects(() => lib.symbol('nope', 'i32()'), /cannot resolve symbol "nope"/);
});

test('closing a library is idempotent and locks out new symbols', async () => {
  const lib = await dlopen('libc.so.6');
  await lib.close();
  assert.equal(lib.closed, true);
  await lib.close(); // no-op, must not throw
  await assert.rejects(() => lib.symbol('strlen', 'i64(str)'), /library #1 is closed/);
});

test('the wire never carries a raw address', () => {
  const ptrCalls = seen.filter(([op]) => op === 'op_ffi_call');
  for (const [, , argsJson] of ptrCalls) {
    for (const a of JSON.parse(argsJson)) {
      if (a.t === 'ptr') {
        assert.equal(typeof a.v, 'number', 'a ptr argument is an opaque number handle');
        assert.ok(a.v >= 0);
      }
    }
  }
});

