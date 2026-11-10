// Smoke test for `server.adopted()` and the channel-close event.
//
// The native bridge is mocked: `op_net_adopted_wait` resolves on an adopt batch
// or a channel close, exactly like the engine's async op. The test pins that the
// JS loop ends when the channel closes (no AbortSignal), yields adopted sockets,
// and still honours an explicit AbortSignal without a 0 ms polling loop.

import { test, assert } from 'test:runner'

let nextServerId = 1;
let waitCalls = 0;
let waitReplies = [];
let waitDelayMs = 0;

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const nextWaitReply = () => {
  const reply = waitReplies.shift() ?? { ids: [], closed: true };
  if (waitDelayMs === 0) return reply;
  return delay(waitDelayMs).then(() => reply);
};

globalThis.core = {
  op(name, ...args) {
    switch (name) {
      case 'op_net_serve':
        return { id: nextServerId++, port: args[0].port ?? 0 };
      case 'op_net_close':
        return undefined;
      case 'op_net_adopted_wait':
        waitCalls++;
        return nextWaitReply();
      case 'op_worker_is_worker':
        return false;
      default:
        throw new Error(`unexpected op ${name}`);
    }
  },
};

const { serve, Response } = await import('../rt/net.js');


await test('adopted ends when the channel closes without a signal', async () => {
  waitCalls = 0;
  waitReplies = [{ ids: [], closed: true }];
  const server = serve({ adopt: 'close-only' }, () => new Response('x'));
  const adopted = [];
  for await (const socket of server.adopted()) adopted.push(socket);
  assert.equal(adopted.length, 0, 'no sockets were adopted');
  assert.equal(waitCalls, 1, 'one wait observed the close, no re-poll');
  server.close();
});

await test('adopted yields sockets from the wait batch then ends on close', async () => {
  waitCalls = 0;
  waitReplies = [{ ids: [7, 9], closed: true }];
  const server = serve({ adopt: 'batch' }, () => new Response('x'));
  const adopted = [];
  for await (const socket of server.adopted()) adopted.push(socket.connId);
  assert.deepEqual(adopted, [7, 9]);
  assert.equal(waitCalls, 1);
  server.close();
});

await test('an explicit AbortSignal still ends an idle adopted loop', async () => {
  waitCalls = 0;
  waitReplies = [];
  waitDelayMs = 10;
  const controller = new AbortController();
  const server = serve({ adopt: 'abort' }, () => new Response('x'));
  const consume = (async () => {
    for await (const socket of server.adopted(controller.signal)) void socket;
  })();
  setTimeout(() => controller.abort(), 5);
  const outcome = await Promise.race([consume.then(() => 'ended'), delay(500).then(() => 'timeout')]);
  assert.equal(outcome, 'ended', 'the aborted loop returns');
  assert.ok(waitCalls <= 3, `abort does not busy-loop the waiter (${waitCalls} waits)`);
  waitDelayMs = 0;
  server.close();
});
