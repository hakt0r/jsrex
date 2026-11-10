// Smoke test for the pluggable deploy guard store and the durable cell store.
//
// Drives createDeployGuard() against a fake async key/value backend, then
// createCellGuardStore() against a fake cell to pin expiry, sweep and the
// cells.open({ class, id }) contract without booting the engine.

import { test, assert } from 'test:runner'
import { createDeployGuard } from '../rt/deploy/guard.js';
import { createCellGuardStore } from '../rt/deploy/guard-store.js';
import { deploy } from '../rt/deploy/handler.js';

const encoder = new TextEncoder();

const noop = () => {};
const tick = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));

const to_bytes = (value) => (typeof value === 'string' ? encoder.encode(value) : value);

const key_name = (key) => (typeof key === 'string' ? key : new TextDecoder().decode(key));

const create_mutex = () => {
  const tails = new Map();
  const run = (key, task) => {
    const previous = tails.get(key) ?? Promise.resolve();
    const result = previous.then(task, task);
    const tail = result.then(noop, noop);
    tails.set(key, tail);
    tail.then(() => {
      if (tails.get(key) === tail) tails.delete(key);
    });
    return result;
  };
  return { run };
};

const fake_store = (options = {}) => {
  const values = new Map();
  const mutex = create_mutex();
  const store = {
    values,
    get: async (key) => {
      await tick();
      return values.get(key) ?? null;
    },
    set: async (key, value) => {
      await tick();
      values.set(key, value);
    },
    delete: async (key) => {
      await tick();
      values.delete(key);
    },
    scan: async (prefix) => [...values.keys()].filter((key) => key.startsWith(prefix)),
  };
  if (options.lock === true) store.lock = (key, task) => mutex.run(key, task);
  return store;
};

const held_error = (code) => {
  const error = new Error(code);
  error.code = code;
  return error;
};

const take_lease = (leases, id, owner, ttl) => {
  const held = leases.get(id);
  if (held && held.owner !== owner) throw held_error('AlreadyExists');
  const lease = { owner, epoch: (held?.epoch ?? 0) + 1, ttl };
  leases.set(id, lease);
  return { ...lease };
};

const renew_lease = (leases, id, lease) => {
  const held = leases.get(id);
  if (!held || held.owner !== lease.owner) throw held_error('PermissionDenied');
  held.epoch += 1;
  return { ...held };
};

const release_lease = (leases, id, lease) => {
  if (leases.get(id)?.owner === lease.owner) leases.delete(id);
};

const fake_cells = () => {
  const values = new Map();
  const leases = new Map();
  const stats = { commits: 0, open: null, opens: [], closed: false };
  const cell_of = (options) => {
    const id = String(options.id);
    return {
      get: async (key) => values.get(key_name(key)) ?? null,
      put: async (key, value) => {
        values.set(key_name(key), to_bytes(value));
      },
      delete: async (key) => {
        values.delete(key_name(key));
      },
      scan: async (prefix = '') =>
        [...values.entries()]
          .filter(([key]) => key.startsWith(prefix))
          .map(([key, value]) => [to_bytes(key), value]),
      commit: async () => {
        stats.commits += 1;
      },
      lease: async ({ owner, ttl }) => take_lease(leases, id, owner, ttl),
      renew: async (lease) => renew_lease(leases, id, lease),
      release: async (lease) => release_lease(leases, id, lease),
      close: async () => {
        stats.closed = true;
        leases.delete(id);
      },
    };
  };
  const cells = {
    open: async (options) => {
      stats.open = options;
      stats.opens.push(options);
      return cell_of(options);
    },
  };
  return { cells, values, leases, stats };
};

const auth_request = (method, url, token = 'secret') => ({
  method,
  url,
  headers: { get: (name) => (name.toLowerCase() === 'authorization' ? 'Bearer ' + token : null) },
});

const fake_apps = () => ({
  list: () => [],
  push: () => Promise.resolve(),
  remove: () => Promise.resolve(),
});

await test('the default guard stays synchronous and in-process', () => {
  const guard = createDeployGuard({ replay: true });
  const principal = { kind: 'jwt', jti: 'local-1' };
  assert.equal(guard.admit(principal, 'app.example', { replay: true }), null);
  const denied = guard.admit(principal, 'app.example', { replay: true });
  assert.equal(denied.error, 'replayed');
  assert.equal(typeof denied.then, 'undefined');
});

await test('replay is rejected across two guards sharing a store', async () => {
  const store = fake_store();
  const now = 1_000_000;
  const principal = { kind: 'jwt', jti: 'shared-replay' };
  const first = createDeployGuard({ store, replay: true, now: () => now });
  const second = createDeployGuard({ store, replay: true, now: () => now });

  assert.equal(await first.admit(principal, 'app.example', { replay: true }), null);
  assert.equal((await second.admit(principal, 'app.example', { replay: true })).error, 'replayed');
  assert.ok(store.values.has('replay:shared-replay'));
});

await test('replay expires and the stored entry is treated as absent', async () => {
  const store = fake_store();
  let now = 1_000_000;
  const guard = createDeployGuard({ store, replay: true, replayTtl: 5_000, now: () => now });
  const principal = { kind: 'jwt', jti: 'expiring-replay' };

  assert.equal(await guard.admit(principal, 'app.example', { replay: true }), null);
  assert.equal((await guard.admit(principal, 'app.example', { replay: true })).error, 'replayed');

  now += 120_000;
  assert.equal(await guard.admit(principal, 'app.example', { replay: true }), null);
});

await test('the rate budget is shared across guards', async () => {
  const store = fake_store();
  const now = 1_000_000;
  const principal = { kind: 'jwt', jti: 'shared-rate' };
  const first = createDeployGuard({ store, rateLimit: { limit: 2, windowMs: 1_000 }, now: () => now });
  const second = createDeployGuard({ store, rateLimit: { limit: 2, windowMs: 1_000 }, now: () => now });

  assert.equal(await first.admit(principal, 'app.example'), null);
  assert.equal(await first.admit(principal, 'app.example'), null);
  const limited = await second.admit(principal, 'app.example');
  assert.equal(limited.error, 'rate_limited');
  assert.equal(limited.retryAfter, 1);
  assert.ok(store.values.has('rate:shared-rate:app.example'));
});

await test('two guards cannot both consume the same jti', async () => {
  const store = fake_store({ lock: true });
  const now = 1_000_000;
  const principal = { kind: 'jwt', jti: 'raced-replay' };
  const first = createDeployGuard({ store, replay: true, now: () => now });
  const second = createDeployGuard({ store, replay: true, now: () => now });

  const results = await Promise.all([
    first.admit(principal, 'app.example', { replay: true }),
    second.admit(principal, 'app.example', { replay: true }),
  ]);

  assert.equal(results.filter((result) => result === null).length, 1);
  assert.equal(results.filter((result) => result?.error === 'replayed').length, 1);
});

await test('concurrent rate increments on one key do not lose counts', async () => {
  const store = fake_store({ lock: true });
  const now = 1_000_000;
  const principal = { kind: 'jwt', jti: 'raced-rate' };
  const limit = { limit: 100, windowMs: 60_000 };
  const guards = [
    createDeployGuard({ store, rateLimit: limit, now: () => now }),
    createDeployGuard({ store, rateLimit: limit, now: () => now }),
  ];

  const results = await Promise.all(
    Array.from({ length: 60 }, (_, index) => guards[index % 2].admit(principal, 'app.example'))
  );

  assert.ok(results.every((result) => result === null));
  assert.equal(JSON.parse(store.values.get('rate:raced-rate:app.example')).count, 60);
});

await test('guards do not serialize decisions on unrelated keys', async () => {
  const store = fake_store({ lock: true });
  const gate = Promise.withResolvers();
  const seen = [];
  const locked = store.lock;
  store.lock = (key, task) => {
    seen.push(key);
    if (key !== 'replay:blocked') return locked(key, task);
    return locked(key, async () => {
      await gate.promise;
      return task();
    });
  };
  const guard = createDeployGuard({ store, replay: true, now: () => 1_000_000 });

  const blocked = guard.admit({ jti: 'blocked' }, 'app.example', { replay: true });
  await tick(10);
  const other = await guard.admit({ jti: 'other' }, 'app.example', { replay: true });

  assert.equal(other, null);
  assert.deepEqual(seen.sort(), ['replay:blocked', 'replay:other']);
  gate.resolve();
  assert.equal(await blocked, null);
});

await test('the rate window resets at its fixed boundary', async () => {
  const store = fake_store();
  let now = 1_000_000;
  const guard = createDeployGuard({ store, rateLimit: { limit: 1, windowMs: 1_000 }, now: () => now });
  const principal = { kind: 'jwt', jti: 'window-rate' };

  assert.equal(await guard.admit(principal, 'app.example'), null);
  assert.equal((await guard.admit(principal, 'app.example')).error, 'rate_limited');

  now += 1_000;
  assert.equal(await guard.admit(principal, 'app.example'), null);
});

await test('revocation written by one guard is visible to another', async () => {
  const store = fake_store();
  const writer = createDeployGuard({ store });
  const reader = createDeployGuard({ store });

  await writer.revoke('leaked-jti');
  assert.equal(await reader.isRevoked({ jti: 'leaked-jti' }), true);
  assert.equal((await reader.admit({ jti: 'leaked-jti' }, 'app.example')).error, 'revoked');
  assert.equal(await reader.isRevoked({ jti: 'fine-jti' }), false);
  assert.ok(store.values.has('revoked:leaked-jti'));
});

await test('a revoked store entry can carry a finite expiry', async () => {
  const store = fake_store();
  const principal = { jti: 'temporary-revocation' };
  store.values.set('revoked:temporary-revocation', JSON.stringify({ expiresAt: 2_000 }));
  const guard = createDeployGuard({ store, now: () => 1_000 });

  assert.equal(await guard.isRevoked(principal), true);
  assert.equal((await guard.admit(principal, 'app.example')).error, 'revoked');

  const later = createDeployGuard({ store, now: () => 5_000 });
  assert.equal(await later.isRevoked(principal), false);
  assert.equal(store.values.has('revoked:temporary-revocation'), false);
});

await test('the handler awaits an async guard store', async () => {
  const store = fake_store();
  const guard = createDeployGuard({ store, replay: true });
  const handler = deploy({ root: '/tmp', apps: fake_apps(), token: 'secret', guard });

  const first = await handler(auth_request('DELETE', 'http://node/_deploy?host=app.example'));
  assert.equal(first.status, 204);
  const second = await handler(auth_request('DELETE', 'http://node/_deploy?host=app.example'));
  assert.equal(second.status, 401);
});

await test('the cell store opens the default class and state id', async () => {
  const fake = fake_cells();
  const store = createCellGuardStore({ cells: fake.cells });

  await store.set('replay:one', JSON.stringify({ expiresAt: 0 }), 0);
  assert.deepEqual(fake.stats.open, { class: 'deploy-guard', id: 'state' });
  assert.equal(await store.get('replay:one'), JSON.stringify({ expiresAt: 0 }));
  assert.ok(fake.stats.commits > 0);
});

await test('the cell store deletes an expired value on read', async () => {
  const fake = fake_cells();
  const store = createCellGuardStore({ cells: fake.cells });
  const value = JSON.stringify({ count: 1, resetAt: 1, expiresAt: 5 });

  await store.set('rate:x', value, 0);
  assert.equal(await store.get('rate:x'), null);
  assert.equal(fake.values.has('rate:x'), false);
});

await test('the cell store sweep removes only expired keys under the prefix', async () => {
  const fake = fake_cells();
  const store = createCellGuardStore({ cells: fake.cells });

  await store.set('replay:live', JSON.stringify({ expiresAt: 9_000 }), 0);
  await store.set('replay:dead', JSON.stringify({ expiresAt: 5 }), 0);
  await store.set('rate:dead', JSON.stringify({ expiresAt: 5 }), 0);

  assert.deepEqual(await store.sweep({ prefix: 'replay:', now: 1_000 }), { removed: 1 });
  assert.equal(fake.values.has('replay:live'), true);
  assert.equal(fake.values.has('replay:dead'), false);
  assert.equal(fake.values.has('rate:dead'), true);
});

await test('the cell store applies its default ttl when expiresAt is missing', async () => {
  const fake = fake_cells();
  const store = createCellGuardStore({ cells: fake.cells, ttl: 60_000 });
  const before = Date.now();

  await store.set('replay:ttl', JSON.stringify({ count: 1 }), undefined);
  const text = new TextDecoder().decode(fake.values.get('replay:ttl'));
  const record = JSON.parse(text);
  assert.ok(record.expiresAt >= before + 59_000);
});

await test('the cell store scans keys and closes its cell', async () => {
  const fake = fake_cells();
  const store = createCellGuardStore({ cells: fake.cells, class: 'custom-guard' });

  await store.set('replay:a', JSON.stringify({ expiresAt: 0 }), 0);
  await store.set('rate:a', JSON.stringify({ expiresAt: 0 }), 0);
  assert.deepEqual(await store.scan('replay:'), ['replay:a']);
  assert.equal(fake.stats.open.class, 'custom-guard');

  await store.close();
  assert.equal(fake.stats.closed, true);
});

await test('two cell stores sharing cells exclude the same replay key', async () => {
  const fake = fake_cells();
  const principal = { jti: 'cell-raced-replay' };
  const first = createDeployGuard({ store: createCellGuardStore({ cells: fake.cells }), replay: true });
  const second = createDeployGuard({ store: createCellGuardStore({ cells: fake.cells }), replay: true });

  const results = await Promise.all([
    first.admit(principal, 'app.example', { replay: true }),
    second.admit(principal, 'app.example', { replay: true }),
  ]);

  assert.equal(results.filter((result) => result === null).length, 1);
  assert.equal(results.filter((result) => result?.error === 'replayed').length, 1);
});

await test('the cell store lock serializes the same key', async () => {
  const fake = fake_cells();
  const store = createCellGuardStore({ cells: fake.cells });
  const order = [];
  const gate = Promise.withResolvers();

  const first = store.lock('replay:same', async () => {
    order.push('a');
    await gate.promise;
  });
  const second = store.lock('replay:same', async () => {
    order.push('b');
  });

  await tick(20);
  assert.deepEqual(order, ['a']);
  gate.resolve();
  await Promise.all([first, second]);
  assert.deepEqual(order, ['a', 'b']);
  await store.close();
});

await test('the cell store lock delegates opaque keys to supplied locks', async () => {
  const fake = fake_cells();
  const seen = [];
  const locks = {
    run: (key, task) => {
      seen.push(key);
      return task();
    },
  };
  const store = createCellGuardStore({ cells: fake.cells, locks });

  assert.equal(await store.lock('rate:user:app.example', () => 'ok'), 'ok');
  assert.equal(await store.lock('rate:user:app.example', () => 'again'), 'again');
  assert.equal(seen.length, 2);
  assert.equal(seen[0], seen[1]);
  assert.match(seen[0], /^[0-9a-f]{16}$/);
});

await test('the cell store closes the locks it created', async () => {
  const fake = fake_cells();
  const store = createCellGuardStore({ cells: fake.cells });

  await store.lock('replay:one', () => 'ok');
  assert.ok(fake.stats.opens.some((entry) => entry.class === 'deploy-guard-locks'));

  await store.close();
  assert.equal(fake.stats.closed, true);
  assert.equal(fake.leases.size, 0);
});

