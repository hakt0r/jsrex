// Smoke tests for the durable cell-backed guard store.
import { test, assert } from 'test:runner'
import { createDeployGuard } from '../rt/deploy/guard.js'
import { createCellGuardStore } from '../rt/deploy/guard-store.js'
import { fake_cells, tick } from './guard_store_helpers.js'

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
