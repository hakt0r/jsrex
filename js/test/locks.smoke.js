import { test, assert } from 'test:runner'
import { createCellLocks } from '../rt/deploy/lock.js';

const the_error = (error) => error;
const tick = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));

const held = (code) => {
  const error = new Error(code);
  error.code = code;
  return error;
};

const create_fake_cell = (state, log) => ({
  get fail_renew() {
    return state.fail_renew;
  },
  set fail_renew(value) {
    state.fail_renew = value;
  },
  async lease({ owner, ttl }) {
    log.push(['lease', state.id, owner]);
    if (state.lease !== null && state.lease.owner !== owner) throw held('AlreadyExists');
    state.epoch += 1;
    state.lease = { owner, epoch: state.epoch, ttl };
    return { ...state.lease };
  },
  async renew(lease) {
    log.push(['renew', state.id, lease.owner]);
    if (state.fail_renew) throw held('PermissionDenied');
    if (state.lease === null || state.lease.owner !== lease.owner) throw held('PermissionDenied');
    state.epoch += 1;
    state.lease = { ...state.lease, epoch: state.epoch };
    return { ...state.lease };
  },
  async release(lease) {
    log.push(['release', state.id, lease.owner]);
    if (state.lease !== null && state.lease.owner === lease.owner) state.lease = null;
  },
  async close() {
    log.push(['close', state.id]);
    state.lease = null;
  },
});

const create_fake_cells = () => {
  const space = new Map();
  const log = [];
  const state_of = (cell_class, id) => {
    const key = cell_class + '/' + id;
    if (!space.has(key)) space.set(key, { id, lease: null, epoch: 0, fail_renew: false, cell: null });
    return space.get(key);
  };
  const open = async ({ class: cell_class, id }) => {
    const state = state_of(cell_class, id);
    state.cell ??= create_fake_cell(state, log);
    return state.cell;
  };
  return { open, log, state: state_of };
};

await test('a cell lock acquires before the task and releases after it', async () => {
  const cells = create_fake_cells();
  const locks = createCellLocks({ cells, ttl: 1_000 });
  const order = [];

  const result = await locks.run('a.example', () => {
    order.push('task');
    return 'value';
  });

  assert.equal(result, 'value');
  assert.deepEqual(order, ['task']);
  assert.deepEqual(
    cells.log.map(([kind]) => kind),
    ['lease', 'release']
  );
});

await test('the same host serializes while different hosts stay parallel', async () => {
  const cells = create_fake_cells();
  const locks = createCellLocks({ cells, retry: 5, wait: 1_000 });
  const started = [];
  const gate = Promise.withResolvers();

  const first = locks.run('a.example', async () => {
    started.push('a1');
    await gate.promise;
  });
  const second = locks.run('a.example', async () => {
    started.push('a2');
  });
  const other = locks.run('b.example', async () => {
    started.push('b');
  });

  await tick(20);
  assert.deepEqual(started, ['a1', 'b']);
  gate.resolve();
  await Promise.all([first, second, other]);
  assert.deepEqual(started, ['a1', 'b', 'a2']);
});

await test('a busy lease retries until it can acquire', async () => {
  const cells = create_fake_cells();
  const cell = await cells.open({ class: 'locks', id: 'busy.example' });
  const held_lease = await cell.lease({ owner: 'other-node', ttl: 1_000 });
  const locks = createCellLocks({ cells, retry: 5, wait: 1_000 });

  setTimeout(() => cell.release(held_lease), 25);
  const result = await locks.run('busy.example', () => 'acquired');

  assert.equal(result, 'acquired');
  const attempts = cells.log.filter(([kind, id]) => kind === 'lease' && id === 'busy.example');
  assert.ok(attempts.length >= 2);
});

await test('a lease that stays busy times out with a clear error', async () => {
  const cells = create_fake_cells();
  const cell = await cells.open({ class: 'locks', id: 'full.example' });
  const held_lease = await cell.lease({ owner: 'other-node', ttl: 1_000 });
  const locks = createCellLocks({ cells, retry: 5, wait: 30 });

  const error = await locks.run('full.example', () => 'never').catch(the_error);

  assert.ok(error instanceof Error);
  assert.equal(error.message, 'rt:deploy: lock timeout for full.example');
  await cell.release(held_lease);
});

await test('the lease renews while the task runs', async () => {
  const cells = create_fake_cells();
  const locks = createCellLocks({ cells, ttl: 30, retry: 5, wait: 1_000 });

  const result = await locks.run('renew.example', async () => {
    await tick(80);
    return 'renewed';
  });

  assert.equal(result, 'renewed');
  const renewals = cells.log.filter(([kind, id]) => kind === 'renew' && id === 'renew.example');
  assert.ok(renewals.length >= 2);
});

await test('a failed renew rejects the run instead of continuing', async () => {
  const cells = create_fake_cells();
  const cell = await cells.open({ class: 'locks', id: 'lost.example' });
  cell.fail_renew = true;
  const locks = createCellLocks({ cells, ttl: 30, retry: 5, wait: 1_000 });

  const error = await locks
    .run('lost.example', async () => {
      await tick(80);
      return 'ignored';
    })
    .catch(the_error);

  assert.ok(error instanceof Error);
  assert.equal(error.code, 'PermissionDenied');
  const renewals = cells.log.filter(([kind, id]) => kind === 'renew' && id === 'lost.example');
  assert.equal(renewals.length, 1);
});

await test('close releases every cached cell handle', async () => {
  const cells = create_fake_cells();
  const locks = createCellLocks({ cells, ttl: 1_000 });

  await locks.run('a.example', () => 'a');
  await locks.run('b.example', () => 'b');
  await locks.close();

  const closed = cells.log
    .filter(([kind]) => kind === 'close')
    .map(([, id]) => id)
    .sort();
  assert.deepEqual(closed, ['a.example', 'b.example']);
});

