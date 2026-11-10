// A `rt:workers` demo: spawn a worker that runs another jsrex runtime on its own
// thread, receive its message, and shut it down.
//
//   jsrex run examples/workers.js
//
// The worker's arrivals land as a signal update per tick (contracts.md §4); the
// tick's own `op_worker_drain` delivers them. Message passing is point-to-point,
// so a channel — not an emitter — is the right shape on both sides.
import { Worker } from "rt:workers";

// The worker specifier must be absolute or `rt:` (a bare relative one has no
// referrer). `import.meta.url` gives us the absolute URL of this module; swap the
// filename to point at the child. (`URL` is not part of the embedded surface.)
const child = import.meta.url.replace(/[^/]*$/, "worker_child.js");
const worker = new Worker(child, { name: "demo-child" });

let received = null;
const start = Date.now();
while (Date.now() - start < 3000 && received === null) {
  globalThis.__jsrexTick(); // one ring/signals drain per tick
  if (worker.messages.value.length > 0) {
    received = worker.messages.value;
    break;
  }
  await new Promise((resolve) => setTimeout(resolve, 5));
}

if (received === null) throw new Error("worker never replied");
console.log("worker said:", JSON.stringify(received));

await worker.shutdown();
console.log("worker state:", worker.state.value); // 1 == TERMINATED
