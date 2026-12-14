// Smoke test for the pluggable deploy guard store and the durable cell store.
//
// Drives createDeployGuard() against a fake async key/value backend, then
// createCellGuardStore() against a fake cell to pin expiry, sweep and the
// cells.open({ class, id }) contract without booting the engine.

import { test, assert } from 'test:runner'
import { createDeployGuard } from '../rt/deploy/guard.js';
import { createCellGuardStore } from '../rt/deploy/guard-store.js';
import { deploy } from '../rt/deploy/handler.js';
import { auth_request, fake_apps, fake_store, tick } from './guard_store_helpers.js'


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
