// Smoke tests for streaming response/request bodies and SSE on rt:net.
import { test, assert } from 'test:runner'
import { PONG, arenaChunk, drainStream, net } from './net_harness.js'

const { fetch, Request, Response, EventSource } = await import('../rt/net.js')

await test('Response streams a ReadableStream body through the descriptor', () => {
  const streamed = new Response(new ReadableStream({ start(controller) { controller.close(); } }));
  assert.throws(() => streamed.bodyBytes, TypeError, 'a stream has no buffered bytes');
  const descriptor = streamed.toDescriptor(1, 'net', 2);
  assert.equal(descriptor.stream, 900);
  assert.equal(descriptor.body, null);
  assert.equal(descriptor.sse, false);
  assert.ok(!descriptor.headers.includes('content-length'), 'a stream carries no content-length');
  const bytes = new Response(new Uint8Array([7, 8]));
  assert.deepEqual([...bytes.bodyBytes], [7, 8]);
  assert.throws(() => new Response(new Blob(['x'])), TypeError);
});

await test('A response body with no downstream credit is cancelled after the stall limit', async () => {
  const body = await import('../rt/net/body.js')
  const savedNow = Date.now
  let now = 1_000_000
  Date.now = () => now
  net.streamWindow = 0
  net.streamQueued = 0
  net.streamCanceled = false
  body.openStream(new ReadableStream({ pull() {} }), 'net', 4242, 1, null)
  body.flushStreams(4242, 'net')
  assert.equal(net.streamCanceled, false, 'a freshly blocked body is not cancelled')
  now += 10 * 60 * 1000
  body.flushStreams(4242, 'net')
  assert.equal(net.streamCanceled, true, 'a body blocked past the stall limit is cancelled')
  Date.now = savedNow
  net.streamWindow = 256 * 1024
})

await test('An unread response body is released after the stall limit', async () => {
  const body = await import('../rt/net/body.js')
  const savedNow = Date.now
  let now = 5_000_000
  Date.now = () => now
  let cancelled = 0
  body.streamBody(async () => ({ chunks: [], done: false }), async () => { cancelled += 1 }, 77, () => {})
  body.flushResponseBodies()
  assert.equal(cancelled, 0, 'a fresh body is not cancelled')
  now += 10 * 60 * 1000
  body.flushResponseBodies()
  assert.equal(cancelled, 1, 'a body nobody pulls is cancelled after the stall limit')
  Date.now = savedNow
})

await test('rt:net streams >256 KiB without truncation or an unbounded queue', async () => {
  net.streamQueued = 0;
  net.streamAccepted = 0;
  net.streamTerminal = false;
  net.streamCanceled = false;
  const CHUNK = 32 * 1024;
  const TOTAL = 16; // 512 KiB, above the 256 KiB transmit window
  let produced = 0;
  const body = new ReadableStream({
    pull(controller) {
      if (produced === TOTAL) return controller.close();
      controller.enqueue(new Uint8Array(CHUNK).fill(produced & 0xff));
      produced++;
    },
  });
  const { openStream, flushStreams } = await import('../rt/net/body.js');
  openStream(body, 'net', 42, 1);
  let maxQueued = 0;
  let ticks = 0;
  for (; ticks < 500 && !net.streamTerminal; ticks++) {
    drainStream(CHUNK);
    flushStreams(42, 'net');
    maxQueued = Math.max(maxQueued, net.streamQueued);
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  assert.equal(net.streamAccepted, CHUNK * TOTAL, 'every body byte reached native');
  assert.equal(net.streamTerminal, true, 'the terminal chunk was written');
  assert.equal(net.streamCanceled, false, 'the stream was not cancelled');
  assert.ok(maxQueued <= net.streamWindow, `queued bytes stay inside the window (${maxQueued})`);
  assert.ok(ticks < 500, 'the stream finishes without spinning forever');
});

await test('many small writes stay inside the transmit window', async () => {
  net.streamQueued = 0;
  net.streamAccepted = 0;
  net.streamTerminal = false;
  net.streamCanceled = false;
  const CHUNK = 4096;
  const TOTAL = 128; // 512 KiB in 4 KiB chunks
  let produced = 0;
  const body = new ReadableStream({
    pull(controller) {
      if (produced === TOTAL) return controller.close();
      controller.enqueue(new Uint8Array(CHUNK).fill(produced & 0xff));
      produced++;
    },
  });
  const { openStream, flushStreams } = await import('../rt/net/body.js');
  openStream(body, 'net', 43, 1);
  const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

  for (let i = 0; i < 400 && net.streamAccepted < net.streamWindow; i++) {
    flushStreams(43, 'net');
    await tick();
  }
  assert.ok(net.streamAccepted <= net.streamWindow, 'the stalled window is not exceeded');
  const stalled = net.streamAccepted;
  for (let i = 0; i < 50; i++) {
    flushStreams(43, 'net');
    await tick();
  }
  assert.equal(net.streamAccepted, stalled, 'no write is accepted without credit');
  assert.ok(stalled <= net.streamWindow, `queued bytes stay bounded (${stalled})`);

  let ticks = 0;
  for (; ticks < 500 && !net.streamTerminal; ticks++) {
    drainStream(16 * 1024);
    flushStreams(43, 'net');
    await tick();
  }
  assert.equal(net.streamAccepted, CHUNK * TOTAL, 'every chunk eventually reached native');
  assert.equal(net.streamTerminal, true, 'the terminal chunk was written');
  assert.ok(ticks < 500, 'credit reopens as the socket drains');
});

await test('fetch streams the body through op_net_fetch', async () => {
  const res = await fetch('http://example.com/ping');
  assert.equal(res.status, 200);
  assert.equal(await res.text(), 'pong');
});

await test('EventSource parses arena views incrementally and releases every chunk', async () => {
  const encoder = new TextEncoder();
  net.eventQueue = [
    arenaChunk(encoder.encode('event: greeting\ndata: hel')),
    arenaChunk(encoder.encode('lo\n\n')),
  ];
  net.viewReleases = 0;
  const source = new EventSource('http://example.com/events');
  const seen = [];
  for await (const event of source) seen.push(event);
  assert.equal(seen.length, 1, 'one complete frame');
  assert.equal(seen[0].type, 'greeting');
  assert.equal(seen[0].data, 'hello', 'a line split across chunks still decodes');
  assert.equal(source.event.value.data, 'hello', 'the event signal carries the frame');
  assert.equal(net.viewReleases, 2, 'each arena chunk view was released after parsing');
});

await test('a streamed request body is a ReadableStream and bytes() collects it', async () => {
  const { flushRequestStreams } = await import('../rt/net/body.js');
  const enc = new TextEncoder();
  const id = 123;
  net.requestPullQueue.set(id, [enc.encode('hel'), enc.encode('lo')]);
  const req = Request.fromNative('/upload', 'POST', '', null, 1, 42, null, '', id, 'net');
  const collecting = req.bytes();
  const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
  for (let i = 0; i < 20; i++) {
    flushRequestStreams(42, 'net');
    await tick();
  }
  const bytes = await collecting;
  assert.equal(new TextDecoder().decode(bytes), 'hello');
  await assert.rejects(() => req.bytes(), /already consumed/);
});
