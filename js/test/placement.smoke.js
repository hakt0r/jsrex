import { test, assert } from 'test:runner'
import { deploy } from '../rt/deploy/handler.js';
import { createPlacement } from '../rt/deploy/placement.js';
import { Response } from '../rt/net/response.js';

const fake_apps = (overrides = {}) => ({
  list: () => [],
  push: () => Promise.resolve(),
  remove: () => Promise.resolve(),
  ...overrides,
});

const url_node = (id) => ({ id, url: 'http://' + id + ':9000' });

const host_for = (placement, id) => {
  for (let index = 0; index < 10000; index += 1) {
    const host = 'host-' + index + '.example';
    if (placement.resolve(host) === id) return host;
  }
  throw new Error('no host resolves to ' + id);
};

const request = (method, url, headers = {}) => ({
  method,
  url,
  headers: {
    get: (name) => {
      const key = name.toLowerCase();
      if (key === 'authorization') return 'Bearer secret';
      return headers[key] ?? null;
    },
  },
});

const placement_config = (options = {}) =>
  createPlacement({
    nodes: [url_node('node-a'), url_node('node-b'), url_node('node-c'), url_node('node-d')],
    self: 'node-a',
    ...options,
  });

const handler_for = (placement, forward, options = {}) =>
  deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', placement, forward, ...options });

await test('candidates keep the primary first and follow ring order', () => {
  const placement = placement_config();
  const host = host_for(placement, 'node-c');
  assert.equal(placement.resolve(host), 'node-c');
  assert.equal(placement.url(host), 'http://node-c:9000');
  assert.deepEqual(placement.candidates(host).map((node) => node.id), ['node-c', 'node-d', 'node-b']);
});

await test('candidate order is stable across instances', () => {
  const host = host_for(placement_config(), 'node-d');
  const one = placement_config().candidates(host).map((node) => node.id);
  const two = placement_config().candidates(host).map((node) => node.id);
  assert.deepEqual(one, two);
  assert.deepEqual(one, ['node-d', 'node-b', 'node-c']);
});

await test('exclude removes tried ids and urls', () => {
  const placement = placement_config();
  const host = host_for(placement, 'node-c');
  assert.deepEqual(placement.candidates(host, { exclude: ['node-c'] }).map((node) => node.id), ['node-d', 'node-b']);
  assert.deepEqual(
    placement.candidates(host, { exclude: ['http://node-d:9000'] }).map((node) => node.id),
    ['node-c', 'node-b'],
  );
});

await test('healthy filters candidates without changing the primary', () => {
  const placement = createPlacement({
    nodes: [url_node('node-a'), url_node('node-b'), url_node('node-c'), url_node('node-d')],
    self: 'node-a',
    healthy: (id) => id !== 'node-c',
  });
  const host = host_for(placement, 'node-c');
  assert.equal(placement.resolve(host), 'node-c');
  assert.equal(placement.url(host), 'http://node-c:9000');
  assert.deepEqual(placement.candidates(host).map((node) => node.id), ['node-d', 'node-b']);
  assert.equal(placement.owner(host), 'node-d');
});

await test('fallback false leaves only the primary', () => {
  const placement = placement_config({ fallback: false });
  const host = host_for(placement, 'node-c');
  assert.deepEqual(placement.candidates(host).map((node) => node.id), ['node-c']);
  assert.equal(placement.candidates(host, { exclude: ['node-c'] }).length, 0);
});

await test('fallback may supply an explicit order', () => {
  const placement = placement_config({ fallback: ['node-b', 'node-d'] });
  const host = host_for(placement, 'node-c');
  assert.deepEqual(placement.candidates(host).map((node) => node.id), ['node-c', 'node-b', 'node-d']);
});

await test('primary down: the fallback serves', async () => {
  const placement = placement_config();
  const host = host_for(placement, 'node-b');
  const calls = [];
  const forward = async (outgoing, url) => {
    calls.push({ outgoing, url });
    if (url.startsWith('http://node-b')) throw new Error('down');
    return new Response(null, { status: 204 });
  };
  const handler = handler_for(placement, forward);
  const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host));

  assert.equal(response.status, 204);
  assert.deepEqual(calls.map((call) => call.url), ['http://node-b:9000/_deploy', 'http://node-c:9000/_deploy']);
  assert.equal(calls[1].outgoing.headers.get('x-jsrex-forward-tried').split(',').includes('node-b'), true);
  assert.equal(calls[1].outgoing.headers.get('x-jsrex-forward-tried').includes('node-a'), true);
});

await test('all owners down: 502 with a clear body', async () => {
  const placement = placement_config();
  const host = host_for(placement, 'node-b');
  const forward = async () => {
    throw new Error('down');
  };
  const handler = handler_for(placement, forward);
  const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host));
  const body = await response.json();

  assert.equal(response.status, 502);
  assert.equal(body.error, 'forward failed');
  assert.equal(body.host, host);
  assert.deepEqual(body.tried, ['node-a', 'node-b', 'node-c', 'node-d']);
});

await test('retryable statuses fail over', async () => {
  for (const status of [429, 502, 503, 504]) {
    const placement = placement_config();
    const host = host_for(placement, 'node-b');
    const calls = [];
    const forward = async (outgoing, url) => {
      calls.push(url);
      if (url.startsWith('http://node-b')) return new Response(null, { status });
      return new Response(null, { status: 204 });
    };
    const handler = handler_for(placement, forward);
    const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host));
    assert.equal(response.status, 204);
    assert.equal(calls.length, 2);
  }
});

await test('auth and validation failures do not fail over', async () => {
  for (const status of [401, 403, 400, 404]) {
    const placement = placement_config();
    const host = host_for(placement, 'node-b');
    let calls = 0;
    const forward = async () => {
      calls += 1;
      return new Response(null, { status });
    };
    const handler = handler_for(placement, forward);
    const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host));
    assert.equal(response.status, status);
    assert.equal(calls, 1);
  }
});

await test('maxForwards bounds the number of attempts', async () => {
  const placement = placement_config();
  const host = host_for(placement, 'node-b');
  let calls = 0;
  const forward = async () => {
    calls += 1;
    throw new Error('down');
  };
  const handler = handler_for(placement, forward, { maxForwards: 1 });
  const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host));

  assert.equal(response.status, 502);
  assert.equal(calls, 1);
});

await test('the public path ignores a spoofed tried header', async () => {
  const placement = placement_config();
  const host = host_for(placement, 'node-b');
  const calls = [];
  const forward = async (outgoing, url) => {
    calls.push(url);
    return new Response(null, { status: 204 });
  };
  const handler = handler_for(placement, forward);
  const headers = { 'x-jsrex-forward-tried': 'node-b,node-c,node-d' };
  const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host, headers));

  assert.equal(response.status, 204);
  assert.deepEqual(calls, ['http://node-b:9000/_deploy']);
});

await test('a forwarded fallback owns the host when it is next in ring order', async () => {
  const placement = placement_config({ self: 'node-c' });
  const host = host_for(placement, 'node-b');
  const removed = [];
  const apps = fake_apps({ remove: (target) => removed.push(target) });
  const handler = deploy({ root: '/tmp', apps, token: 'secret', placement });
  const headers = { 'x-jsrex-forwarded': '1', 'x-jsrex-forward-tried': 'node-b' };
  const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host, headers));

  assert.equal(response.status, 204);
  assert.deepEqual(removed, [host]);
});

await test('a fallback whose placement is not self is not used', async () => {
  const placement = placement_config({ self: 'node-c' });
  const host = host_for(placement, 'node-b');
  const removed = [];
  const apps = fake_apps({ remove: (target) => removed.push(target) });
  const handler = deploy({ root: '/tmp', apps, token: 'secret', placement });
  const headers = { 'x-jsrex-forwarded': '1', 'x-jsrex-forward-tried': 'node-b,node-c' };
  const response = await handler(request('DELETE', 'http://node/_deploy?host=' + host, headers));

  assert.equal(response.status, 508);
  assert.deepEqual(removed, []);
});

