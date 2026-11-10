// Smoke test for Track C's JS surface (rt:signals) and the rt:std contract.
//
// Runs on jsrex through `test:runner`.

import { test, assert } from 'test:runner'
import { signal, computed, effect, batch } from '../rt/signals.js';


test('signal reads and writes', () => {
  const n = signal(1);
  assert.equal(n.value, 1);
  n.value = 2;
  assert.equal(n.value, 2);
});

test('computed is lazy and derived', () => {
  let runs = 0;
  const base = signal(2);
  const doubled = computed(() => {
    runs++;
    return base.value * 2;
  });
  assert.equal(runs, 0, 'computed must not run before it is read');
  assert.equal(doubled.value, 4);
  assert.equal(runs, 1);
  assert.equal(doubled.value, 4, 'cached while inputs are unchanged');
  assert.equal(runs, 1);
  base.value = 3;
  assert.equal(doubled.value, 6);
});

test('effect reacts and is disposable', () => {
  const n = signal(0);
  const seen = [];
  const dispose = effect(() => seen.push(n.value));
  n.value = 1;
  assert.deepEqual(seen, [0, 1]);
  dispose();
  n.value = 2;
  assert.deepEqual(seen, [0, 1], 'disposed effect must stop running');
});

test('batch coalesces into one effect flush', () => {
  const a = signal(0);
  const b = signal(0);
  let flushes = 0;
  const dispose = effect(() => {
    a.value;
    b.value;
    flushes++;
  });
  const before = flushes;
  batch(() => {
    a.value = 1;
    b.value = 2;
  });
  assert.equal(flushes - before, 1, 'one batch ⇒ one effect flush');
  dispose();
});

test('rt:std assembles the live surface', async () => {
  const std = await import('../rt/std.js');
  // Reactive primitives, re-exported from rt:signals.
  for (const name of ['signal', 'computed', 'effect', 'batch']) {
    assert.equal(typeof std[name], 'function', `${name} must be re-exported from rt:std`);
  }
  // The runtime-backed surfaces are no longer stubs: the exports exist and are
  // functions. Calling them outside jsrex (no core.op bridge) fails loudly, which
  // is the point of the single-bridge contract (contracts.md §3).
  for (const name of [
    'serve', 'fetch', // rt:net
    'fileSignal', 'envSignal', 'readFile', 'writeFile', 'stat', 'readDir', // rt:io
    'timeSignal', 'procSignal', 'onSignal', 'metrics', // rt:os
    'join', 'waitGroup', 'semaphore', 'scope', // rt:async
    'Worker', // rt:workers
    'dlopen', 'pointer', // rt:ffi
  ]) {
    assert.equal(typeof std[name], 'function', `${name} must be exported as a function`);
  }
  // `parentPort` is the in-worker message surface: an object, not a function.
  assert.equal(typeof std.parentPort, 'object', 'parentPort must be exported as an object');
  // `serve` now validates its arguments itself (handler must be a function)
  // rather than being a stub that throws `not implemented yet`.
  assert.throws(() => std.serve(), TypeError, 'serve must validate its handler');
});
