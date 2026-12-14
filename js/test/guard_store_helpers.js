// Shared fixtures for the guard store smoke tests.
export const encoder = new TextEncoder();

export const noop = () => {};
export const tick = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));

export const to_bytes = (value) => (typeof value === 'string' ? encoder.encode(value) : value);

export const key_name = (key) => (typeof key === 'string' ? key : new TextDecoder().decode(key));

export const create_mutex = () => {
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

export const fake_store = (options = {}) => {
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

export const held_error = (code) => {
  const error = new Error(code);
  error.code = code;
  return error;
};

export const take_lease = (leases, id, owner, ttl) => {
  const held = leases.get(id);
  if (held && held.owner !== owner) throw held_error('AlreadyExists');
  const lease = { owner, epoch: (held?.epoch ?? 0) + 1, ttl };
  leases.set(id, lease);
  return { ...lease };
};

export const renew_lease = (leases, id, lease) => {
  const held = leases.get(id);
  if (!held || held.owner !== lease.owner) throw held_error('PermissionDenied');
  held.epoch += 1;
  return { ...held };
};

export const release_lease = (leases, id, lease) => {
  if (leases.get(id)?.owner === lease.owner) leases.delete(id);
};

export const fake_cells = () => {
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

export const auth_request = (method, url, token = 'secret') => ({
  method,
  url,
  headers: { get: (name) => (name.toLowerCase() === 'authorization' ? 'Bearer ' + token : null) },
});

export const fake_apps = () => ({
  list: () => [],
  push: () => Promise.resolve(),
  remove: () => Promise.resolve(),
});
