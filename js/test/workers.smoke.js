// Smoke test for Track H's JS surface (rt:workers).
//
// The engine is not available in this build, so we install a mock `core.op`
// bridge that speaks the documented `op_worker_*` protocol, then exercise the
// surface against it. Worker arrivals land in cells; `tick()` mirrors the
// runtime's drain-then-apply so the tests see the same batching contract.

import { test, assert } from 'test:runner'
import { effect } from "../rt/signals.js";

function createMockCore() {
  const table = new Map();
  const cells = new Map();
  const watchers = new Map();
  let nextId = 1;
  let nextCell = 1;

  const alloc = (value) => {
    const cell = nextCell++;
    cells.set(cell, value);
    return cell;
  };

  const core = {
    op(name, ...args) {
      switch (name) {
        case "op_worker_is_worker":
          return false;
        case "op_sig_watch":
          watchers.set(args[0], args[1]);
          return undefined;
        case "op_worker_spawn": {
          const id = nextId++;
          const entry = { toParent: [], state: 0 };
          entry.stateCell = alloc(0);
          entry.messagesCell = alloc([]);
          table.set(id, entry);
          return [id, entry.stateCell, entry.messagesCell];
        }
        case "op_worker_post": {
          const [id, value] = args;
          table.get(id).toParent.push(value);
          return undefined;
        }
        case "op_worker_drain": {
          for (const entry of table.values()) {
            if (entry.toParent.length > 0) {
              cells.set(entry.messagesCell, entry.toParent);
              entry.toParent = [];
            }
            if (cells.get(entry.stateCell) !== entry.state) {
              cells.set(entry.stateCell, entry.state);
            }
          }
          return 0;
        }
        case "op_worker_terminate": {
          const entry = table.get(args[0]);
          if (entry) entry.state = 1;
          return undefined;
        }
        case "op_worker_shutdown": {
          const entry = table.get(args[0]);
          if (entry) entry.state = 1;
          return Promise.resolve();
        }
        case "op_worker_post_to_parent":
        case "op_worker_port_cell":
          return undefined;
        default:
          throw new Error(`mock core: unexpected op ${name}`);
      }
    },
    tick() {
      core.op("op_worker_drain");
      for (const [cell, sig] of watchers) sig.value = cells.get(cell);
    },
  };
  return core;
}

const core = createMockCore();
globalThis.core = core;
const { Worker, parentPort } = await import("../rt/workers.js");


await test("constructing a worker spawns it and exposes signals", async () => {
  const worker = new Worker("./echo.js", { name: "echo" });
  assert.equal(typeof worker.id, "number");
  assert.equal(worker.state.value, 0, "a fresh worker is running");
  assert.deepEqual(worker.messages.value, []);
  await worker.shutdown();
});

await test("postMessage round-trips as a signal update", async () => {
  const worker = new Worker("./echo.js");
  worker.postMessage("hello");
  core.tick();
  assert.deepEqual(worker.messages.value, ["hello"]);
  await worker.shutdown();
});

await test("arrival is one update per tick, not per message", async () => {
  const worker = new Worker("./echo.js");
  let flushes = 0;
  const dispose = effect(() => {
    worker.messages.value;
    flushes++;
  });
  const before = flushes;

  worker.postMessage("a");
  worker.postMessage("b");
  core.tick();

  assert.deepEqual(worker.messages.value, ["a", "b"], "both delivered together");
  assert.equal(flushes - before, 1, "one tick ⇒ one effect flush");
  dispose();
  await worker.shutdown();
});

await test("terminate transitions state as an update", async () => {
  const worker = new Worker("./echo.js");
  worker.terminate();
  core.tick();
  assert.equal(worker.state.value, 1);
  assert.throws(() => worker.postMessage("nope"), /after termination/);
});

await test("parentPort receive is signal-backed", async () => {
  parentPort.postMessage("from-worker");
  assert.deepEqual(parentPort.messages.value, []);
  // A signal, not an emitter: no `.on`, and the value is an array.
  assert.equal(typeof parentPort.messages.value, "object");
  assert.equal(typeof parentPort.on, "undefined");
});
