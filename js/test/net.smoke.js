// Smoke test for rt:net's JS surface.
//
// Runs under the jsrex test runner with a mocked `core.op` bridge: the pure-JS
// Web API classes are exercised directly, and `serve`/`fetch` are driven against the mock so the
// JS↔native contract (contracts.md §3) is pinned without booting the engine.
// The end-to-end behaviour lives in the engine integration tests; this file
// guards the surface shape.

import { test, assert } from 'test:runner'

/// Build one packed `op_net_drain` request blob for the mock bridge.
function makeNetBlob(requests) {
  const enc = new TextEncoder();
  const heads = requests.map((r) => enc.encode(`${r.method} ${r.url} HTTP/1.1\r\nHost: x\r\n\r\n`));
  const count = requests.length;
  const recSize = 48;
  const recStart = 8;
  let poolOff = recStart + count * recSize;
  let total = poolOff;
  for (const h of heads) total += h.length;
  total = (total + 3) & ~3;
  const buf = new Uint8Array(total);
  const u32 = new Uint32Array(buf.buffer);
  u32[0] = count;
  let p = poolOff;
  requests.forEach((_, i) => {
    const b = 2 + i * 12;
    u32[b] = i + 1;
    u32[b + 1] = 1;
    u32[b + 2] = 0xffffffff; // head lives in the blob pool
    u32[b + 3] = p;
    u32[b + 4] = heads[i].length;
    buf.set(heads[i], p);
    p += heads[i].length;
  });
  return buf;
}

const ENTRY = 'file:///app/main.js';
const PONG = new TextEncoder().encode('pong');

// Install the native bridge BEFORE the surface is used. The bridge is read
// lazily on each call.
const calls = [];
let nextWorkerId = 1;

// Arena-view mock: chunks delivered as `bodyRef`s alias a fake arena, so a test
// can prove the SSE parser reads the view and releases it without copying first.
const arenas = new Map();
let nextArena = 1;
let viewReleases = 0;
let eventQueue = [];
const fetchStreams = new Map();
const arenaChunk = (bytes) => {
  const arena = nextArena++;
  arenas.set(arena, bytes);
  return { bodyRef: { arena, offset: 0, len: bytes.length } };
};

// Streaming-response mock: a bounded transmit window that a test drains to
// simulate send completions.
let streamWindow = 256 * 1024;
let streamQueued = 0;
let streamAccepted = 0;
let streamTerminal = false;
let streamCanceled = false;
const requestPullQueue = new Map();
const requestCanceled = [];
const drainStream = (bytes) => {
  streamQueued = Math.max(0, streamQueued - bytes);
};
globalThis.core = {
  op(name, ...args) {
    calls.push({ name, args });
    switch (name) {
      case 'op_net_serve':
        return { id: 42, port: args[0].port ?? 8080 };
      case 'op_net_fetch': {
        // A pull (the body stream asked for more) vs. the initial request.
        if (args[0].streamId != null) {
          const queue = fetchStreams.get(args[0].streamId);
          if (!queue) return { chunks: [{ body: PONG }], done: true };
          if (queue.length === 0) return { chunks: [], done: true };
          return { chunks: [queue.shift()], done: queue.length === 0 };
        }
        if (args[0].url.includes('/events')) {
          fetchStreams.set(2, eventQueue);
          return { streamId: 2, status: 200, statusText: 'OK', headers: [['content-type', 'text/event-stream']] };
        }
        return { streamId: 1, status: 200, statusText: 'OK', headers: [['content-type', 'text/plain']] };
      }
      case 'op_net_connections':
        return 2;
      case 'op_net_sse_new':
        return 77; // a native SSE source cell
      case 'op_net_sse':
        return undefined;
      case 'op_net_drain':
        return { connections: 4, sse: false, blob: makeNetBlob([{ method: 'GET', url: '/tick' }]) };
      case 'op_net_submit':
      case 'op_net_respond':
      case 'op_net_close':
      case 'op_net_handoff':
      case 'op_net_body_register':
        return undefined;
      case 'op_net_stream_open':
        return 900;
      case 'op_net_stream_credit':
        return Math.max(0, streamWindow - streamQueued);
      case 'op_net_stream_write': {
        const chunk = args[2];
        const done = args[3];
        const accepted = Math.min(Math.max(0, streamWindow - streamQueued), chunk.length);
        const terminal = done && accepted === chunk.length;
        streamQueued += accepted;
        streamAccepted += accepted;
        if (terminal) streamTerminal = true;
        return accepted;
      }
      case 'op_net_stream_cancel':
        streamCanceled = true;
        return undefined;
      case 'op_net_request_pull': {
        const queue = requestPullQueue.get(args[1]) ?? [];
        const chunks = queue.length > 0 ? [queue.shift()] : [];
        return { chunks, done: queue.length === 0, cancelled: false };
      }
      case 'op_net_request_cancel':
        requestCanceled.push(args[1]);
        return undefined;
      case 'op_net_ws_events':
        return [];
      case 'op_net_ws_upgrade':
      case 'op_net_ws_server_send':
      case 'op_net_ws_server_ping':
      case 'op_net_ws_server_close':
        return { ok: true };
      // rt:workers — used by `serve({ threads })`.
      case 'op_worker_is_worker':
        return false; // the main runtime
      case 'op_core_entry':
        return ENTRY;
      case 'op_worker_spawn': {
        const id = nextWorkerId++;
        return [id, nextWorkerId++, nextWorkerId++];
      }
      case 'op_sig_watch':
      case 'op_core_wake':
        return undefined;
      case 'op_worker_terminate':
        return undefined;
      case 'op_worker_shutdown':
        return Promise.resolve();
      default:
        throw new Error(`unexpected op ${name}`);
    }
  },
  view(ref) {
    const bytes = arenas.get(ref.arena);
    const view = bytes.subarray(ref.offset, ref.offset + ref.len);
    view.arena = ref.arena;
    view.release = () => {
      viewReleases++;
      arenas.delete(ref.arena);
    };
    return view;
  },
  arena(id) {
    return arenas.get(id).buffer;
  },
};

const {
  serve, fetch, Request, Response, Headers, ServerSentEvent, sse, __dispatch,
  flushServers, adoptSocket, EventSource,
} = await import('../rt/net.js');
const { signal } = await import('../rt/signals.js');
const { parentPort } = await import('../rt/workers.js');


await test('Headers are case-insensitive and preserve repeats', () => {
  const h = new Headers({ 'Content-Type': 'text/plain' });
  h.append('Set-Cookie', 'a=1');
  h.append('set-cookie', 'b=2');
  assert.equal(h.get('CONTENT-TYPE'), 'text/plain');
  assert.deepEqual(h.getSetCookie(), ['a=1', 'b=2']);
  assert.equal(h.has('set-COOKIE'), true);
  h.set('content-type', 'application/json');
  assert.equal(h.get('content-type'), 'application/json');
  assert.equal(h.size, 2);
  assert.equal(h.delete('Set-Cookie'), true);
  assert.equal(h.size, 1);
  assert.throws(() => h.append('bad name', 'x'), TypeError);
});

await test('Cookie repeats combine with semicolons', () => {
  const h = new Headers();
  h.append('cookie', 'a=1');
  h.append('Cookie', 'b=2');
  assert.equal(h.get('cookie'), 'a=1; b=2');
  assert.deepEqual([...h], [['cookie', 'a=1; b=2']]);
});

await test('Request normalizes method and reads a body', async () => {
  const r = new Request('http://example.com/x', {
    method: 'post',
    headers: { 'x-a': '1' },
    body: 'hello',
  });
  assert.equal(r.method, 'POST');
  assert.equal(r.url, 'http://example.com/x');
  assert.equal(r.headers.get('X-A'), '1');
  assert.equal(await r.text(), 'hello');
  assert.ok(r.bodyBytes instanceof Uint8Array);
});

await test('Request rejects unsupported body objects instead of stringifying', () => {
  const url = 'http://example.com/body';
  const bytes = new Request(url, { method: 'POST', body: new Uint8Array([1, 2, 3]) });
  assert.deepEqual([...bytes.bodyBytes], [1, 2, 3]);
  const buffer = new Request(url, { method: 'POST', body: new Uint8Array([4, 5]).buffer });
  assert.deepEqual([...buffer.bodyBytes], [4, 5]);
  assert.equal(new Request(url, { method: 'POST', body: 'ok' }).bodyBytes.length, 2);
  assert.throws(() => new Request(url, { method: 'POST', body: new Blob(['x']) }), TypeError);
  assert.throws(() => new Request(url, { method: 'POST', body: new FormData() }), TypeError);
  assert.throws(() => new Request(url, { method: 'POST', body: { not: 'bytes' } }), TypeError);
  const stream = new ReadableStream();
  assert.equal(new Request(url, { method: 'POST', body: stream })._bodyStream(), stream);
});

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
  streamWindow = 0
  streamQueued = 0
  streamCanceled = false
  body.openStream(new ReadableStream({ pull() {} }), 'net', 4242, 1, null)
  body.flushStreams(4242, 'net')
  assert.equal(streamCanceled, false, 'a freshly blocked body is not cancelled')
  now += 10 * 60 * 1000
  body.flushStreams(4242, 'net')
  assert.equal(streamCanceled, true, 'a body blocked past the stall limit is cancelled')
  Date.now = savedNow
  streamWindow = 256 * 1024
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

await test('Response.json sets a content type and round-trips', async () => {
  const r = Response.json({ ok: true });
  assert.equal(r.status, 200);
  assert.equal(r.ok, true);
  assert.match(r.headers.get('content-type'), /application\/json/);
  assert.deepEqual(await r.json(), { ok: true });
});

await test('ServerSentEvent serializes to the wire format', () => {
  const ev = new ServerSentEvent('a\nb', { event: 'tick', id: '7', retry: 1500 });
  assert.equal(ev.toString(), 'event: tick\nid: 7\nretry: 1500\ndata: a\ndata: b\n\n');
  assert.equal(ServerSentEvent.format('hi'), 'data: hi\n\n');
});

await test('sse() marks a response as an event stream and resolves a cell', () => {
  const src = signal('x');
  const res = sse(src);
  assert.equal(res.headers.get('content-type'), 'text/event-stream');
  assert.equal(res.sseSource, src);
  assert.equal(typeof res.sseCell, 'number', 'sse() allocates a native source cell');
  const descriptor = res.toDescriptor();
  assert.equal(descriptor.sse, true);
  assert.equal(descriptor.sseCell, res.sseCell);
});

await test('serve binds through op_net_serve and exposes a signal', () => {
  calls.length = 0;
  const server = serve({ port: 9090 }, () => new Response('ok'));
  assert.equal(calls[0].name, 'op_net_serve');
  assert.equal(calls[0].args[0].port, 9090);
  assert.equal(server.port, 9090);
  assert.equal(server.connectionCount.value, 0);
  server.close();
  assert.equal(calls.at(-1).name, 'op_net_close');
});

await test('serve({threads}) replicates the module across N worker runtimes', () => {
  calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9091, threads: 3 }, () => new Response('x'));
  const bound = calls.find((c) => c.name === 'op_net_serve');
  assert.equal(bound.args[0].threads, 3, 'the pool size reaches op_net_serve');
  assert.equal(bound.args[0].port, 9091);
  assert.equal(bound.args[0].passTo, 'jsrex-serve-9091', 'the acceptor hands off on the pool channel');
  assert.equal(calls.find((c) => c.name === 'op_core_entry').args.length, 0, 'the entry is read to replicate');
  assert.equal(calls.filter((c) => c.name === 'op_worker_spawn').length, 3, 'one shared-nothing runtime per thread');
  server.close();
});

await test('serve defaults to a single-threaded, shared-state handler', () => {
  calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9092 }, () => new Response('y'));
  const bound = calls.find((c) => c.name === 'op_net_serve');
  assert.equal(bound.args[0].threads, 1);
  assert.equal(bound.args[0].passTo, null, 'no acceptor handoff without threads');
  assert.equal(calls.filter((c) => c.name === 'op_worker_spawn').length, 0, 'no worker runtimes without threads');
  server.close();
});

await test('server.passConnection hands a connection to a channel', () => {
  calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9100 }, () => new Response('x'));
  server.passConnection(7, 'w1');
  const call = calls.find((c) => c.name === 'op_net_handoff');
  assert.deepEqual(call.args, [server.id, 7, 'w1']);
  server.close();
});

await test('serve({passTo}) binds an acceptor with no handler', () => {
  calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9101, passTo: 'w3' });
  const call = calls.find((c) => c.name === 'op_net_serve');
  assert.equal(call.args[0].passTo, 'w3', 'the acceptor passes to the channel');
  server.close();
});

await test('adoptSocket serves handed-in connections and is on parentPort', () => {
  calls.length = 0;
  const server = adoptSocket('w2', () => new Response('y'));
  const call = calls.find((c) => c.name === 'op_net_serve');
  assert.equal(call.args[0].adopt, 'w2');
  assert.equal(server.port, 0);
  assert.equal(typeof parentPort.adoptSocket, 'function', 'parentPort.adoptSocket is installed');
  server.close();
});

await test('__dispatch runs the handler once per batched request', () => {
  const seen = [];
  const server = serve(3000, (req) => {
    seen.push(req.url);
    return Response.json({ path: req.url });
  });
  const out = __dispatch(server.id, {
    connections: 3,
    requests: [
      { url: '/a', method: 'GET' },
      { url: '/b', method: 'POST', body: 'x' },
    ],
  });
  assert.deepEqual(seen, ['/a', '/b'], 'handler called once per request');
  assert.equal(server.connectionCount.value, 3, 'count applied inside batch');
  assert.equal(out.length, 2);
  assert.equal(out[0].status, 200);
  assert.match(out[0].headers, /content-type\0application\/json; charset=utf-8\0/);
  server.close();
});

await test('flushServers dispatches drained requests and submits responses', () => {
  const seen = [];
  const server = serve(4000, (req) => {
    seen.push(req.url);
    return new Response('ok');
  });
  calls.length = 0;
  flushServers();
  assert.deepEqual(seen, ['/tick'], 'the user handler ran for the drained request');
  const names = calls.map((c) => c.name);
  assert.ok(names.includes('op_net_drain'), 'drained via op_net_drain');
  assert.ok(names.includes('op_net_submit'), 'responses submitted via op_net_submit');
  server.close();
});

await test('an sse handler response carries its source cell to native', () => {
  const src = signal('tick');
  const server = serve(5000, () => sse(src));
  calls.length = 0;
  const drained = { connections: 1, requests: [{ url: '/events', method: 'GET' }] };
  const descriptors = __dispatch(server.id, drained);
  assert.equal(descriptors.length, 1);
  assert.equal(descriptors[0].sse, true);
  assert.equal(typeof descriptors[0].sseCell, 'number');
  server.close();
});

await test('rt:net streams >256 KiB without truncation or an unbounded queue', async () => {
  streamQueued = 0;
  streamAccepted = 0;
  streamTerminal = false;
  streamCanceled = false;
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
  for (; ticks < 500 && !streamTerminal; ticks++) {
    drainStream(CHUNK);
    flushStreams(42, 'net');
    maxQueued = Math.max(maxQueued, streamQueued);
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  assert.equal(streamAccepted, CHUNK * TOTAL, 'every body byte reached native');
  assert.equal(streamTerminal, true, 'the terminal chunk was written');
  assert.equal(streamCanceled, false, 'the stream was not cancelled');
  assert.ok(maxQueued <= streamWindow, `queued bytes stay inside the window (${maxQueued})`);
  assert.ok(ticks < 500, 'the stream finishes without spinning forever');
});

await test('many small writes stay inside the transmit window', async () => {
  streamQueued = 0;
  streamAccepted = 0;
  streamTerminal = false;
  streamCanceled = false;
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

  for (let i = 0; i < 400 && streamAccepted < streamWindow; i++) {
    flushStreams(43, 'net');
    await tick();
  }
  assert.ok(streamAccepted <= streamWindow, 'the stalled window is not exceeded');
  const stalled = streamAccepted;
  for (let i = 0; i < 50; i++) {
    flushStreams(43, 'net');
    await tick();
  }
  assert.equal(streamAccepted, stalled, 'no write is accepted without credit');
  assert.ok(stalled <= streamWindow, `queued bytes stay bounded (${stalled})`);

  let ticks = 0;
  for (; ticks < 500 && !streamTerminal; ticks++) {
    drainStream(16 * 1024);
    flushStreams(43, 'net');
    await tick();
  }
  assert.equal(streamAccepted, CHUNK * TOTAL, 'every chunk eventually reached native');
  assert.equal(streamTerminal, true, 'the terminal chunk was written');
  assert.ok(ticks < 500, 'credit reopens as the socket drains');
});

await test('fetch streams the body through op_net_fetch', async () => {
  const res = await fetch('http://example.com/ping');
  assert.equal(res.status, 200);
  assert.equal(await res.text(), 'pong');
});

await test('EventSource parses arena views incrementally and releases every chunk', async () => {
  const encoder = new TextEncoder();
  eventQueue = [
    arenaChunk(encoder.encode('event: greeting\ndata: hel')),
    arenaChunk(encoder.encode('lo\n\n')),
  ];
  viewReleases = 0;
  const source = new EventSource('http://example.com/events');
  const seen = [];
  for await (const event of source) seen.push(event);
  assert.equal(seen.length, 1, 'one complete frame');
  assert.equal(seen[0].type, 'greeting');
  assert.equal(seen[0].data, 'hello', 'a line split across chunks still decodes');
  assert.equal(source.event.value.data, 'hello', 'the event signal carries the frame');
  assert.equal(viewReleases, 2, 'each arena chunk view was released after parsing');
});

await test('a streamed request body is a ReadableStream and bytes() collects it', async () => {
  const { flushRequestStreams } = await import('../rt/net/body.js');
  const enc = new TextEncoder();
  const id = 123;
  requestPullQueue.set(id, [enc.encode('hel'), enc.encode('lo')]);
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
