// Smoke test for rt:net's JS surface.
//
// Runs under the jsrex test runner with a mocked `core.op` bridge: the pure-JS
// Web API classes are exercised directly, and `serve`/`fetch` are driven against the mock so the
// JS↔native contract (contracts.md §3) is pinned without booting the engine.
// The end-to-end behaviour lives in the engine integration tests; this file
// guards the surface shape.

import { test, assert } from 'test:runner'

import { arenaChunk, drainStream, makeNetBlob, net } from './net_harness.js'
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
  net.calls.length = 0;
  const server = serve({ port: 9090 }, () => new Response('ok'));
  assert.equal(net.calls[0].name, 'op_net_serve');
  assert.equal(net.calls[0].args[0].port, 9090);
  assert.equal(server.port, 9090);
  assert.equal(server.connectionCount.value, 0);
  server.close();
  assert.equal(net.calls.at(-1).name, 'op_net_close');
});

await test('serve({threads}) replicates the module across N worker runtimes', () => {
  net.calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9091, threads: 3 }, () => new Response('x'));
  const bound = net.calls.find((c) => c.name === 'op_net_serve');
  assert.equal(bound.args[0].threads, 3, 'the pool size reaches op_net_serve');
  assert.equal(bound.args[0].port, 9091);
  assert.equal(bound.args[0].passTo, 'jsrex-serve-9091', 'the acceptor hands off on the pool channel');
  assert.equal(net.calls.find((c) => c.name === 'op_core_entry').args.length, 0, 'the entry is read to replicate');
  assert.equal(net.calls.filter((c) => c.name === 'op_worker_spawn').length, 3, 'one shared-nothing runtime per thread');
  server.close();
});

await test('serve defaults to a single-threaded, shared-state handler', () => {
  net.calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9092 }, () => new Response('y'));
  const bound = net.calls.find((c) => c.name === 'op_net_serve');
  assert.equal(bound.args[0].threads, 1);
  assert.equal(bound.args[0].passTo, null, 'no acceptor handoff without threads');
  assert.equal(net.calls.filter((c) => c.name === 'op_worker_spawn').length, 0, 'no worker runtimes without threads');
  server.close();
});

await test('server.passConnection hands a connection to a channel', () => {
  net.calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9100 }, () => new Response('x'));
  server.passConnection(7, 'w1');
  const call = net.calls.find((c) => c.name === 'op_net_handoff');
  assert.deepEqual(call.args, [server.id, 7, 'w1']);
  server.close();
});

await test('serve({passTo}) binds an acceptor with no handler', () => {
  net.calls.length = 0;
  const server = serve({ host: '127.0.0.1', port: 9101, passTo: 'w3' });
  const call = net.calls.find((c) => c.name === 'op_net_serve');
  assert.equal(call.args[0].passTo, 'w3', 'the acceptor passes to the channel');
  server.close();
});

await test('adoptSocket serves handed-in connections and is on parentPort', () => {
  net.calls.length = 0;
  const server = adoptSocket('w2', () => new Response('y'));
  const call = net.calls.find((c) => c.name === 'op_net_serve');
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
  net.calls.length = 0;
  flushServers();
  assert.deepEqual(seen, ['/tick'], 'the user handler ran for the drained request');
  const names = net.calls.map((c) => c.name);
  assert.ok(names.includes('op_net_drain'), 'drained via op_net_drain');
  assert.ok(names.includes('op_net_submit'), 'responses submitted via op_net_submit');
  server.close();
});

await test('an sse handler response carries its source cell to native', () => {
  const src = signal('tick');
  const server = serve(5000, () => sse(src));
  net.calls.length = 0;
  const drained = { connections: 1, requests: [{ url: '/events', method: 'GET' }] };
  const descriptors = __dispatch(server.id, drained);
  assert.equal(descriptors.length, 1);
  assert.equal(descriptors[0].sse, true);
  assert.equal(typeof descriptors[0].sseCell, 'number');
  server.close();
});
