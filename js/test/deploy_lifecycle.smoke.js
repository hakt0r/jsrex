// Smoke test for rt:deploy lifecycle primitives: per-host serialization,
// replay/revocation/rate guarding, the audit hook, and temporary probes.
//
// Runs on jsrex through `test:runner`; staging via rt:io is exercised by the
// engine integration tests, so these checks drive the control plane through
// DELETE and the pure primitives directly.

import { test, assert } from 'test:runner'
import { packBundle } from '../rt/deploy/bundle.js';
import { deploy } from '../rt/deploy/handler.js';
import { createHostLocks } from '../rt/deploy/lock.js';
import { createPlacement } from '../rt/deploy/placement.js';
import { probe } from '../rt/deploy/probe.js';
import { Response } from '../rt/net/response.js';
import { router } from '../rt/net/router.js';

const the_error = (error) => error;
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

const auth_request = (method, url, token = 'secret') => ({
  method,
  url,
  headers: { get: (name) => (name.toLowerCase() === 'authorization' ? 'Bearer ' + token : null) },
});

const fake_apps = (overrides = {}) => ({
  list: () => [],
  push: () => Promise.resolve(),
  remove: () => Promise.resolve(),
  ...overrides,
});

const install_io = () => {
  globalThis.core = {
    op(name) {
      if (name === 'op_io_mkdir' || name === 'op_io_write_file') return Promise.resolve();
      throw new Error('mock core: unexpected op ' + name);
    },
  };
};

await test('a failed host task does not wedge the queue', async () => {
  const locks = createHostLocks();
  const first = locks.run('a.example', () => {
    throw new Error('boom');
  });
  const failed = await first.catch(the_error);
  assert.ok(failed instanceof Error);
  assert.equal(await locks.run('a.example', () => 'ok'), 'ok');
});

await test('same-host removes serialize while different hosts stay parallel', async () => {
  const started = [];
  const gates = new Map();
  const apps = fake_apps({
    remove: async (host) => {
      started.push(host);
      const gate = gates.get(host);
      if (gate) await gate.promise;
    },
  });
  const handler = deploy({ root: '/tmp', apps, token: 'secret', replay: false });

  const gate = Promise.withResolvers();
  gates.set('a.example', gate);
  const first = handler(auth_request('DELETE', 'http://node/_deploy?host=a.example'));
  await tick();
  const second = handler(auth_request('DELETE', 'http://node/_deploy?host=a.example'));
  const other = handler(auth_request('DELETE', 'http://node/_deploy?host=b.example'));
  await tick();
  assert.deepEqual(started, ['a.example', 'b.example']);

  gate.resolve();
  await Promise.all([first, second, other]);
  assert.deepEqual(started, ['a.example', 'b.example', 'a.example']);
});

await test('malformed control requests keep their response shape', async () => {
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', replay: false });
  const missing_host = await handler(auth_request('DELETE', 'http://node/_deploy'));
  assert.equal(missing_host.status, 400);
  const unsupported = await handler(auth_request('PUT', 'http://node/_deploy?host=a.example'));
  assert.equal(unsupported.status, 405);
});

await test('onDeploy receives principal, host, version, status and duration', async () => {
  const events = [];
  const handler = deploy({
    root: '/tmp',
    apps: fake_apps(),
    token: 'secret',
    replay: false,
    onDeploy: (event) => events.push(event),
  });

  const response = await handler(auth_request('DELETE', 'http://node/_deploy?host=app.example'));
  assert.equal(response.status, 204);
  assert.equal(events.length, 1);

  const [event] = events;
  assert.equal(event.principal.kind, 'static');
  assert.equal(event.host, 'app.example');
  assert.equal(event.version, null);
  assert.equal(event.status, 204);
  assert.equal(typeof event.duration, 'number');
});

await test('an unauthenticated request is not audited', async () => {
  const events = [];
  const handler = deploy({
    root: '/tmp',
    apps: fake_apps(),
    token: 'secret',
    replay: false,
    onDeploy: (event) => events.push(event),
  });
  const response = await handler(auth_request('DELETE', 'http://node/_deploy?host=app.example', 'wrong'));
  assert.equal(response.status, 401);
  assert.equal(events.length, 0);
});

await test('probe serves one temporary inspection and then disappears', async () => {
  const apps = fake_apps({
    list: () => [{ host: 'app.example', version: 'v1', dir: '/srv/app', entry: 'index.js' }],
  });
  const now = 1_000;
  const created = probe({ apps, now: () => now, ttl: 500, random: () => 'abc' });

  assert.equal(created.path, '/_probe/abc');
  assert.deepEqual(created.inspect().apps, [{ host: 'app.example', version: 'v1' }]);

  const request = { method: 'GET', url: 'http://node/_probe/abc', headers: { get: () => null } };
  const response = await created.handler(request);
  assert.equal(response.status, 200);
  assert.deepEqual(await response.json(), {
    probe: '/_probe/abc',
    created: 1_000,
    expires: 1_500,
    apps: [{ host: 'app.example', version: 'v1' }],
  });

  assert.equal((await created.handler(request)).status, 404);

  let mounted = null;
  const routes = { get: (path, handler) => (mounted = { path, handler }) };
  created.mount(routes);
  assert.equal(mounted.path, created.path);
});

await test('probe.close unmounts its route', async () => {
  const removed = [];
  const routes = { get: () => {}, remove: (path) => removed.push(path) };
  const created = probe({ apps: fake_apps(), random: () => 'gone' });
  created.mount(routes);
  created.close();
  assert.deepEqual(removed, ['/_probe/gone']);
});

await test('probe.once physically unmounts after serving', async () => {
  const removed = [];
  const routes = { get: () => {}, remove: (path) => removed.push(path) };
  const created = probe({ apps: fake_apps(), random: () => 'once' });
  created.mount(routes);
  const request = { method: 'GET', url: 'http://node' + created.path, headers: { get: () => null } };
  assert.equal((await created.handler(request)).status, 200);
  assert.deepEqual(removed, ['/_probe/once']);
  assert.equal(created.gone(), true);
  assert.deepEqual(created.inspect(), { apps: [] });
});

await test('probe TTL physically unmounts its route', async () => {
  const removed = [];
  const routes = { get: () => {}, remove: (path) => removed.push(path) };
  const created = probe({ apps: fake_apps(), ttl: 20, once: false });
  created.mount(routes);
  await new Promise((resolve) => setTimeout(resolve, 80));
  assert.deepEqual(removed, [created.path]);
  assert.equal(created.gone(), true);
  const request = { method: 'GET', url: 'http://node' + created.path, headers: { get: () => null } };
  assert.equal((await created.handler(request)).status, 404);
});

await test('probe.close is idempotent and clears its timer', async () => {
  const removed = [];
  const routes = { get: () => {}, remove: (path) => removed.push(path) };
  const created = probe({ apps: fake_apps(), ttl: 20, once: false, random: () => 'twice' });
  created.mount(routes);
  created.close();
  created.close();
  await new Promise((resolve) => setTimeout(resolve, 50));
  assert.deepEqual(removed, ['/_probe/twice']);
  assert.deepEqual(created.inspect(), { apps: [] });
});

await test('router.remove physically unmounts a route', async () => {
  const routes = router().get('/x', () => ({ status: 200 }));
  const request = { method: 'GET', url: 'http://node/x', headers: { get: () => null } };
  assert.equal((await routes.handler(request)).status, 200);
  routes.unmount('/x');
  assert.equal((await routes.handler(request)).status, 404);
});

await test('placement hashes deterministically and local keeps the node', () => {
  const hashed = createPlacement({ nodes: ['node-a', 'node-b', 'node-c'], self: 'node-a' });
  assert.equal(hashed.resolve('app.example'), hashed.resolve('APP.EXAMPLE:443'));
  assert.ok(['node-a', 'node-b', 'node-c'].includes(hashed.resolve('other.example')));
  const local = createPlacement({ nodes: ['node-a', 'node-b'], self: 'node-b', strategy: 'local' });
  assert.equal(local.resolve('anything.example'), 'node-b');
  assert.equal(local.url('anything.example'), null);
  assert.deepEqual(local.check('anything.example'), { host: 'anything.example', node: 'node-b', url: null, local: true });
});

await test('placement resolves ids and urls deterministically', () => {
  const config = {
    nodes: [{ id: 'node-a', url: 'http://a:9000' }, { id: 'node-b', url: 'http://b:9000' }],
    self: 'node-a',
  };
  const one = createPlacement(config);
  const two = createPlacement(config);
  for (const host of ['a.example', 'b.example', 'c.example', 'd.example']) {
    assert.equal(one.resolve(host), two.resolve(host));
    assert.equal(one.url(host), two.url(host));
  }
  const host = ['x.example', 'y.example', 'z.example', 'w.example'].find(
    (candidate) => one.resolve(candidate) === 'node-b',
  );
  assert.equal(one.url(host), 'http://b:9000');
  assert.deepEqual(one.check(host), { host, node: 'node-b', url: 'http://b:9000', local: false });
});

await test('a misplaced removal returns 409 with the owning node', async () => {
  const placement = createPlacement({ nodes: ['node-a', 'node-b'], self: 'node-a' });
  const host = ['x.example', 'y.example', 'z.example'].find((candidate) => placement.resolve(candidate) !== 'node-a');
  const apps = fake_apps();
  const handler = deploy({ root: '/tmp', apps, token: 'secret', placement });
  const response = await handler(auth_request('DELETE', 'http://node/_deploy?host=' + host));
  assert.equal(response.status, 409);
  assert.equal(response.headers.get('x-placement-node'), 'node-b');
});

const OTHER_NODE_HOSTS = ['x.example', 'y.example', 'z.example', 'w.example', 'v.example'];

const other_node_host = (placement) =>
  OTHER_NODE_HOSTS.find((candidate) => placement.resolve(candidate) !== 'node-a');

const placed_nodes = () =>
  createPlacement({
    nodes: [
      { id: 'node-a', url: 'http://node-a:9000' },
      { id: 'node-b', url: 'http://node-b:9000/' },
    ],
    self: 'node-a',
  });

await test('a misplaced push forwards the body and auth headers', async () => {
  const placement = placed_nodes();
  const host = other_node_host(placement);
  const bundle = await packBundle({
    host,
    entry: 'index.js',
    files: [{ path: 'index.js', bytes: new TextEncoder().encode('export default {}') }],
  });
  const calls = [];
  const forward = async (outgoing, url) => {
    calls.push({ outgoing, url });
    return new Response(JSON.stringify({ relayed: true }), {
      status: 202,
      headers: { 'content-type': 'application/json', connection: 'close', 'x-upstream': 'yes' },
    });
  };
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', placement, forward });
  const request = {
    method: 'POST',
    url: 'http://node/_deploy',
    headers: {
      get: (name) => {
        const key = name.toLowerCase();
        if (key === 'authorization') return 'Bearer secret';
        if (key === 'content-type') return 'application/x-jsrex-bundle';
        return null;
      },
    },
    bytes: async () => bundle,
  };

  const response = await handler(request);
  assert.equal(response.status, 202);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, 'http://node-b:9000/_deploy');
  assert.equal(calls[0].outgoing.method, 'POST');
  assert.equal(calls[0].outgoing.headers.get('authorization'), 'Bearer secret');
  assert.equal(calls[0].outgoing.headers.get('content-type'), 'application/x-jsrex-bundle');
  assert.equal(calls[0].outgoing.headers.get('x-jsrex-forwarded'), '1');
  assert.deepEqual(calls[0].outgoing.body, bundle);
  assert.equal(response.headers.get('x-upstream'), 'yes');
  assert.equal(response.headers.get('connection'), null);
  assert.deepEqual(await response.json(), { relayed: true });
});

await test('a misplaced removal forwards as a bodyless DELETE', async () => {
  const placement = placed_nodes();
  const host = other_node_host(placement);
  const calls = [];
  const forward = async (outgoing, url) => {
    calls.push({ outgoing, url });
    return new Response(null, { status: 204 });
  };
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', placement, forward });
  const response = await handler(auth_request('DELETE', 'http://node/_deploy?host=' + host));

  assert.equal(response.status, 204);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, 'http://node-b:9000/_deploy');
  assert.equal(calls[0].outgoing.method, 'DELETE');
  assert.equal(calls[0].outgoing.body, undefined);
  assert.equal(calls[0].outgoing.headers.get('authorization'), 'Bearer secret');
});

await test('a request that already carries x-jsrex-forwarded is refused', async () => {
  const placement = placed_nodes();
  const host = other_node_host(placement);
  let forwarded = 0;
  const forward = async () => {
    forwarded += 1;
    return new Response(null, { status: 204 });
  };
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', placement, forward });
  const request = {
    method: 'DELETE',
    url: 'http://node/_deploy?host=' + host,
    headers: {
      get: (name) => {
        const key = name.toLowerCase();
        if (key === 'authorization') return 'Bearer secret';
        if (key === 'x-jsrex-forwarded') return '1';
        return null;
      },
    },
  };

  const response = await handler(request);
  assert.equal(response.status, 508);
  assert.equal(forwarded, 0);
  assert.equal(response.headers.get('x-placement-node'), 'node-b');
});

await test('a local host never forwards', async () => {
  const placement = placed_nodes();
  const localHost = OTHER_NODE_HOSTS.find((candidate) => placement.resolve(candidate) === 'node-a');
  let forwarded = 0;
  const forward = async () => {
    forwarded += 1;
    return new Response(null, { status: 204 });
  };
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', placement, forward });
  const response = await handler(auth_request('DELETE', 'http://node/_deploy?host=' + localHost));

  assert.equal(response.status, 204);
  assert.equal(forwarded, 0);
});

await test('the owning node handles a forwarded request locally', async () => {
  const placement = createPlacement({
    nodes: [
      { id: 'node-a', url: 'http://node-a:9000' },
      { id: 'node-b', url: 'http://node-b:9000' },
    ],
    self: 'node-b',
  });
  const host = other_node_host(placement);
  let forwarded = 0;
  const forward = async () => {
    forwarded += 1;
    return new Response(null, { status: 204 });
  };
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', placement, forward });
  const request = {
    method: 'DELETE',
    url: 'http://node/_deploy?host=' + host,
    headers: {
      get: (name) => {
        const key = name.toLowerCase();
        if (key === 'authorization') return 'Bearer secret';
        if (key === 'x-jsrex-forwarded') return '1';
        return null;
      },
    },
  };

  const response = await handler(request);
  assert.equal(response.status, 204);
  assert.equal(forwarded, 0);
});

await test('certs bind before push and unbind after removal', async () => {
  install_io();
  const events = [];
  const certs = {
    bind: async (host) => events.push(['bind', host]),
    unbind: async (host) => events.push(['unbind', host]),
  };
  const apps = fake_apps({ push: async () => events.push(['push']) });
  const handler = deploy({ root: '/tmp', apps, token: 'secret', certs });
  const bundle = await packBundle({
    host: 'cert.example',
    entry: 'index.js',
    files: [{ path: 'index.js', bytes: new TextEncoder().encode('export default {}') }],
  });
  const request = {
    method: 'POST',
    url: 'http://node/_deploy',
    headers: { get: (name) => (name.toLowerCase() === 'authorization' ? 'Bearer secret' : null) },
    bytes: async () => bundle,
  };
  assert.equal((await handler(request)).status, 201);
  assert.deepEqual(events.slice(0, 2), [['bind', 'cert.example'], ['push']]);
  assert.equal((await handler(auth_request('DELETE', 'http://node/_deploy?host=cert.example'))).status, 204);
  assert.deepEqual(events.at(-1), ['unbind', 'cert.example']);
  globalThis.core = undefined;
});

await test('a failed cert bind aborts before apps.push', async () => {
  install_io();
  let pushed = 0;
  const certs = { bind: async () => Promise.reject(new Error('bad cert')) };
  const apps = fake_apps({
    push: () => {
      pushed += 1;
      return Promise.resolve();
    },
  });
  const handler = deploy({ root: '/tmp', apps, token: 'secret', certs });
  const bundle = await packBundle({
    host: 'cert.example',
    entry: 'index.js',
    files: [{ path: 'index.js', bytes: new TextEncoder().encode('export default {}') }],
  });
  const request = {
    method: 'POST',
    url: 'http://node/_deploy',
    headers: { get: (name) => (name.toLowerCase() === 'authorization' ? 'Bearer secret' : null) },
    bytes: async () => bundle,
  };
  assert.equal((await handler(request)).status, 500);
  assert.equal(pushed, 0);
  globalThis.core = undefined;
});

await test('a lost lease fails the deploy with 503 not owner', async () => {
  const apps = fake_apps({
    fenced: true,
    leased: false,
    remove: async () => {
      const error = new Error('not owner');
      error.code = 'not_owner';
      throw error;
    },
  });
  const handler = deploy({ root: '/tmp', apps, token: 'secret' });
  const response = await handler(auth_request('DELETE', 'http://node/_deploy?host=app.example'));
  assert.equal(response.status, 503);
  assert.deepEqual(await response.json(), { error: 'not owner' });
  assert.equal(response.headers.get('cache-control'), 'no-store');
});

await test('a deploy lease without an acquire-capable table fails closed', async () => {
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', lease: { owner: 'node-a' } });
  const response = await handler(auth_request('DELETE', 'http://node/_deploy?host=app.example'));
  assert.equal(response.status, 503);
  assert.deepEqual(await response.json(), { error: 'not owner' });
});

await test('createHostLocks accepts a custom fenced backend', async () => {
  const calls = [];
  const backend = {
    run: (host, task) => {
      calls.push(host);
      return task();
    },
  };
  const locks = createHostLocks(backend);
  assert.equal(locks, backend);
  assert.equal(await locks.run('a.example', () => 1), 1);
  assert.deepEqual(calls, ['a.example']);
});

await test('probe expires after its TTL when it is not consumed', async () => {
  const apps = fake_apps();
  let now = 5_000;
  const created = probe({ apps, now: () => now, ttl: 500, once: false });

  const request = { method: 'GET', url: 'http://node' + created.path, headers: { get: () => null } };
  assert.equal((await created.handler(request)).status, 200);
  now += 501;
  assert.equal((await created.handler(request)).status, 404);
  assert.equal(created.gone(), true);
});

await test('probe accepts custom inspection and can be closed early', async () => {
  const created = probe({ inspect: () => ({ ok: true }), random: () => 'custom' });
  assert.deepEqual(created.inspect(), { ok: true });
  const request = { method: 'GET', url: 'http://node/_probe/custom', headers: { get: () => null } };
  assert.equal((await created.handler(request)).status, 200);
  created.close();
  assert.equal((await created.handler(request)).status, 404);
});

