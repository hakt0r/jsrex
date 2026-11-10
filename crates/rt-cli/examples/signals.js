// A deterministic `rt:std` demo: the reactive primitives and the batch rule.
//
//   jsrex run examples/signals.js
//
// `rt:std` re-exports `signal`/`computed`/`effect`/`batch` from `rt:signals`;
// `batch()` collapses many writes into one effect flush (contracts.md §4).
import { signal, computed, effect, batch } from "rt:std";

const a = signal(1);
const b = signal(2);
const sum = computed(() => a.value + b.value);

let flushes = 0;
const stop = effect(() => {
  sum.value;
  flushes++;
});

console.log("sum =", sum.value); // 3

batch(() => {
  a.value = 10;
  b.value = 20;
});

console.log("sum =", sum.value, "flushes =", flushes); // 30 flushes = 2
stop();
