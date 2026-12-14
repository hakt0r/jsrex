// Smoke tests for deploy forwarding and placement routing.
import { test, assert } from 'test:runner'
import { packBundle } from '../rt/deploy/bundle.js'
import { deploy } from '../rt/deploy/handler.js'
import { createPlacement } from '../rt/deploy/placement.js'
import { Response } from '../rt/net/response.js'
import {
  OTHER_NODE_HOSTS,
  auth_request,
  fake_apps,
  other_node_host,
  placed_nodes,
} from './deploy_helpers.js'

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
