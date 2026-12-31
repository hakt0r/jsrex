// Smoke test for Track F's JS surface (rt:os).
//
// Runs under the jsrex test runner. The test installs a fake `core.op` bridge
// and asserts that each surface function calls exactly the frozen op with the
// right arguments and hands back a signal.
// The native behaviour itself is covered by `cargo test -p rt-os`.

import { test, assert } from 'test:runner'
import * as os from '../rt/os.js';


const FUNCTIONS = ['timeSignal', 'procSignal', 'onSignal', 'metrics', 'unwatch', 'args', 'which'];

test('the frozen surface is exported', () => {
  for (const name of FUNCTIONS) {
    assert.equal(typeof os[name], 'function', `${name} must be a function`);
  }
  assert.equal(os.ops.TIME_SIGNAL, 'op_os_time_signal');
  assert.equal(os.ops.PROC_SIGNAL, 'op_os_proc_signal');
  assert.equal(os.ops.ON_SIGNAL, 'op_os_on_signal');
  assert.equal(os.ops.METRICS, 'op_os_metrics');
  assert.equal(os.ops.UNWATCH, 'op_os_unwatch');
  assert.equal(os.ops.ARGS, 'op_os_args');
  assert.equal(os.SIG.SIGINT, 2);
  assert.equal(os.SIG.SIGTERM, 15);
});

test('without a bridge it fails loudly', () => {
  const bridge = globalThis.core;
  globalThis.core = undefined;
  assert.throws(() => os.timeSignal(10), /runtime bridge \(core\.op\)/);
  globalThis.core = bridge;
});

// --- fake native bridge -----------------------------------------------------

// The mock mimics the runtime's `bind()` contract: creation ops allocate a cell,
// `op_sig_cell_read` returns that cell's current value (NaN for rich cells like
// `procSignal`), and `op_sig_watch` is the pure-JS registration.
const calls = [];
let nextCell = 100;
const cellValues = new Map();

globalThis.core = {
  op(name, ...args) {
    calls.push([name, ...args]);
    if (name === os.ops.METRICS) {
      const ids = { connections: 11, in_flight_ops: 12, cells: 13, ticks: 14 };
      for (const id of Object.values(ids)) cellValues.set(id, 0);
      return ids;
    }
    if (name === 'op_sig_cell_read') {
      const v = cellValues.get(args[0]);
      return v === undefined ? NaN : v;
    }
    if (name === 'op_sig_watch') {
      return undefined; // pure-JS registration; no native op
    }
    if (name === os.ops.ARGS) {
      return ['/app.js', 'alpha', 'beta'];
    }
    if (name === os.ops.WHICH) {
      return args[0] === 'cp' ? '/bin/cp' : null;
    }
    if (name === os.ops.KILL_PID) return undefined;
    if (name === os.ops.UID) return 1000;
    if (name === os.ops.GID) return 100;
    if (name === 'op_os_output') {
      return { code: 0, success: true, signal: null, stdout: new Uint8Array(), stderr: new Uint8Array() };
    }
    // A creation op: allocate a cell. `procSignal` holds a rich state, so its
    // cheap numeric read is NaN and `bind` keeps the `null` initial value.
    const id = nextCell++;
    cellValues.set(id, name === os.ops.PROC_SIGNAL ? NaN : 0);
    return id;
  },
};

test('timeSignal calls op_os_time_signal(ms) and registers interest', () => {
  calls.length = 0;
  const s = os.timeSignal(250);
  assert.deepEqual(calls[0], ['op_os_time_signal', 250]);
  assert.ok(
    calls.some((c) => c[0] === 'op_sig_watch' && c[1] === s.cellId),
    'bind must register the cell via op_sig_watch',
  );
  assert.ok(
    calls.some((c) => c[0] === 'op_sig_cell_read' && c[1] === s.cellId),
    'bind must read the cell once',
  );
  assert.equal(s.value, 0);
  assert.equal(typeof s.cellId, 'number');
});

test('procSignal calls op_os_proc_signal(pid)', () => {
  calls.length = 0;
  const s = os.procSignal(4321);
  assert.deepEqual(calls[0], ['op_os_proc_signal', 4321]);
  assert.equal(s.value, null, 'a rich cell reads back as NaN, keeping the null default');
});

test('onSignal calls op_os_on_signal(signo)', () => {
  calls.length = 0;
  const s = os.onSignal(os.SIG.SIGTERM);
  assert.deepEqual(calls[0], ['op_os_on_signal', 15]);
  assert.equal(s.value, 0);
});

test('metrics returns four bound signals from op_os_metrics', () => {
  calls.length = 0;
  const m = os.metrics();
  assert.equal(calls[0][0], 'op_os_metrics');
  assert.equal(m.connectionCount.cellId, 11);
  assert.equal(m.inFlightOps.cellId, 12);
  assert.equal(m.cellCount.cellId, 13);
  assert.equal(m.tickCount.cellId, 14);
});

test('args calls op_os_args and returns the runtime arguments', () => {
  calls.length = 0;
  assert.deepEqual(os.args(), ['/app.js', 'alpha', 'beta']);
  assert.deepEqual(calls, [['op_os_args']]);
});

test('unwatch passes the cell id through', () => {
  const s = os.timeSignal(5);
  calls.length = 0;
  os.unwatch(s);
  assert.deepEqual(calls, [['op_os_unwatch', s.cellId]]);
});

test('which resolves an executable through op_os_which', () => {
  calls.length = 0;
  assert.equal(os.which('cp'), '/bin/cp');
  assert.deepEqual(calls, [['op_os_which', 'cp']]);
  assert.equal(os.which('not-a-command'), null);
});

test('kill resolves signal names and uid/gid read the OS values', () => {
  calls.length = 0;
  assert.equal(os.kill(4321, 'SIGKILL'), true);
  assert.deepEqual(calls.at(-1), ['op_os_kill_pid', 4321, 9]);
  calls.length = 0;
  assert.equal(os.uid(), 1000);
  assert.equal(os.gid(), 100);
  assert.deepEqual(calls, [['op_os_uid'], ['op_os_gid']]);
});

await test('PATH exposes latent commands that build a Command', async () => {
  const cp = os.PATH.cp;
  assert.ok(cp instanceof os.LatentCommand, 'PATH.cp is a LatentCommand');
  assert.equal(cp.program, 'cp');
  calls.length = 0;
  const out = await cp('src/', 'dst/').output();
  const call = calls.find((entry) => entry[0] === 'op_os_output');
  assert.equal(call[1].prog, '/bin/cp');
  assert.deepEqual(call[1].args, ['src/', 'dst/']);
  assert.equal(out.code, 0);
});
