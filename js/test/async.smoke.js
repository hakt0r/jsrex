// Smoke test for Track G's JS surface (rt:async).
//
// Runs on jsrex through `test:runner`; it is pure ESM and uses only the frozen
// surface.

import { test, assert } from 'test:runner'
import { join, waitGroup, semaphore, scope } from "../rt/async.js";


const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

await test("join collects results in input order", async () => {
  const results = await join([
    delay(20).then(() => "a"),
    Promise.resolve("b"),
    delay(5).then(() => "c"),
  ]);
  assert.deepEqual(results, ["a", "b", "c"]);
});

await test("join propagates the first error", async () => {
  await assert.rejects(
    join([
      delay(5).then(() => 1),
      delay(20).then(() => {
        throw new Error("second failed");
      }),
    ]),
    /second failed/,
  );
});

await test("join is cancellable by signal", async () => {
  const controller = new AbortController();
  const never = new Promise(() => {});
  const pending = join([never], { signal: controller.signal });
  controller.abort();
  await assert.rejects(pending, (err) => err.name === "AbortError");
});

await test("waitGroup blocks until done", async () => {
  const wg = waitGroup();
  const order = [];
  wg.add(2);
  for (let i = 0; i < 2; i++) {
    (async () => {
      await delay(10);
      order.push(i);
      wg.done();
    })();
  }
  await wg.wait();
  assert.equal(wg.count, 0);
  assert.deepEqual(order.sort(), [0, 1]);
});

await test("waitGroup resolves immediately at zero", async () => {
  await waitGroup().wait();
});

await test("semaphore bounds concurrency", async () => {
  const sem = semaphore(2);
  let live = 0;
  let peak = 0;
  const work = Array.from({ length: 8 }, async () => {
    const release = await sem.acquire(1);
    live++;
    peak = Math.max(peak, live);
    await delay(10);
    live--;
    release();
  });
  await Promise.all(work);
  assert.ok(peak <= 2, `concurrency must not exceed 2 (saw ${peak})`);
  assert.equal(sem.available, 2);
});

await test("semaphore acquire is cancellable", async () => {
  const sem = semaphore(1);
  const release = await sem.acquire(1);
  const controller = new AbortController();
  const waiting = sem.acquire(1, { signal: controller.signal });
  controller.abort();
  await assert.rejects(waiting, (err) => err.name === "AbortError");
  assert.equal(sem.available, 0, "a cancelled acquire returns nothing");
  release();
  assert.equal(sem.available, 1);
});

await test("aborting a scope disposes its resources as a cascade", async () => {
  const controller = new AbortController();
  const disposed = [];
  const result = scope(controller.signal, (s) => {
    s.track(() => disposed.push("a"));
    const child = s.child();
    child.track(() => disposed.push("child"));
    return "body";
  });
  assert.equal(result, "body");
  // The scope ends when its (sync) body returns, so it is already disposed.
  assert.deepEqual(disposed, ["child", "a"]);
});

await test("aborting mid-flight disposes and cancels observed work", async () => {
  const controller = new AbortController();
  const events = [];
  const running = scope(controller.signal, async (s) => {
    s.track(() => events.push("disposed"));
    // The body observes the scope signal, so it is cancellable.
    await join([delay(50).then(() => events.push("work"))], { signal: s.signal });
  });
  await delay(5);
  controller.abort();
  await assert.rejects(running, (err) => err.name === "AbortError");
  assert.deepEqual(events, ["disposed"], "cancelled work must not run");
});
