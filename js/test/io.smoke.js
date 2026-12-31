// Smoke test for Track E's JS surface (rt:io).
//
// Runs under the jsrex test runner with a mock `globalThis.core` that records
// `op(name, ...args)` calls. That proves the surface routes every native access
// through the frozen `core.op` bridge and uses the right op names/shapes.

import { test, assert } from 'test:runner'
import * as io from '../rt/io.js';


const bytes = (...b) => new Uint8Array(b);

// A mock runtime: records calls, returns canned values keyed by op name.
function installMock() {
  const calls = [];
  const cells = new Map([
    [7, bytes(104, 105)], // "hi"
    [8, 'value'],
  ]);
  globalThis.core = {
    op(name, ...args) {
      calls.push([name, ...args]);
      switch (name) {
        case 'op_core_asset_read':
          return null;
        case 'op_io_read_file':
          return bytes(104, 105);
        case 'op_io_write_file':
          return undefined;
        case 'op_io_write_fd':
          return args[1].length;
        case 'op_io_close_fd':
          return undefined;
        case 'op_io_dup_fd':
          return 4;
        case 'op_io_append_file':
          return undefined;
        case 'op_io_stat':
          return { size: 2, isFile: true };
        case 'op_io_read_dir':
          return ['a.txt', 'b.txt'];
        case 'op_io_file_signal':
          return 7;
        case 'op_io_env_signal':
          return 8;
        case 'op_sig_cell_read':
          return cells.get(args[0]);
        case 'op_sig_watch':
          return undefined;
        default:
          throw new Error(`unexpected op ${name}`);
      }
    },
  };
  return calls;
}

await test('op names are namespaced and frozen', () => {
  assert.ok(Object.isFrozen(io.OP));
  for (const name of Object.values(io.OP)) {
    assert.match(name, /^op_io_/);
  }
  assert.equal(io.OP.FILE_SIGNAL, 'op_io_file_signal');
  assert.equal(io.OP.CHMOD, 'op_io_chmod');
});

await test('the frozen six are exported as functions', () => {
  for (const name of ['readFile', 'writeFile', 'appendFile', 'stat', 'readDir', 'fileSignal', 'envSignal']) {
    assert.equal(typeof io[name], 'function', `${name} must be a function`);
  }
});

await test('without a runtime, native calls fail loudly', async () => {
  globalThis.core = undefined;
  await assert.rejects(() => io.stat('/x'), /core\.op is unavailable/);
  await assert.rejects(() => io.readFile('/x'), /core\.op is unavailable/);
  assert.throws(() => io.envSignal('K'), /core\.op is unavailable/);
});

await test('file ops route through core.op', async () => {
  const calls = installMock();

  const got = await io.readFile('/tmp/f');
  assert.deepEqual(got, bytes(104, 105));
  assert.deepEqual(calls.at(-1), ['op_io_read_file', '/tmp/f']);

  assert.equal(await io.readFile('/tmp/f', { encoding: 'utf8' }), 'hi');

  await io.writeFile('/tmp/f', 'x');
  const [wname, wpath, wdata] = calls.at(-1);
  assert.equal(wname, 'op_io_write_file');
  assert.equal(wpath, '/tmp/f');
  assert.deepEqual(wdata, new TextEncoder().encode('x'));

  assert.deepEqual(await io.stat('/tmp/f'), { size: 2, isFile: true });
  assert.equal(calls.at(-1)[0], 'op_io_stat');

  assert.deepEqual(io.readDir('/tmp'), ['a.txt', 'b.txt']);
  assert.equal(calls.at(-1)[0], 'op_io_read_dir');

  await io.appendFile('/tmp/f', 'more');
  const [aname, apath, adata] = calls.at(-1);
  assert.equal(aname, 'op_io_append_file');
  assert.equal(apath, '/tmp/f');
  assert.deepEqual(adata, new TextEncoder().encode('more'));
});

await test('inherited-fd helpers route bytes, dup and close through core.op', async () => {
  const calls = installMock();
  assert.equal(await io.writeFd(3, 'abc'), 3);
  assert.deepEqual(calls.at(-1), ['op_io_write_fd', 3, new TextEncoder().encode('abc')]);
  assert.equal(io.dupFd(3), 4);
  assert.deepEqual(calls.at(-1), ['op_io_dup_fd', 3]);
  io.closeFd(3);
  assert.deepEqual(calls.at(-1), ['op_io_close_fd', 3]);
});

await test('encoded readFile releases its owned arena view', async () => {
  let released = 0
  const view = Object.assign(bytes(104, 105), { release: () => (released += 1) })
  globalThis.core = {
    op(name) {
      if (name === 'op_core_asset_read') return null
      if (name === 'op_io_read_file') return { arena: 1, offset: 0, len: 2 }
      throw new Error(`unexpected op ${name}`)
    },
    view: () => view,
  }
  assert.equal(await io.readFile('/tmp/f', { encoding: 'utf8' }), 'hi')
  assert.equal(released, 1)
  released = 0
  const raw = await io.readFile('/tmp/f')
  assert.equal(raw, view)
  assert.equal(released, 0)
});

await test('fileSignal binds a native cell to a signal', () => {
  const calls = installMock();
  const sig = io.fileSignal('/tmp/f');
  assert.deepEqual(sig.value, bytes(104, 105));
  const names = calls.map((c) => c[0]);
  assert.ok(names.includes('op_io_file_signal'));
  assert.ok(names.includes('op_sig_cell_read'));
  assert.ok(names.includes('op_sig_watch'));
  assert.deepEqual(calls.find((c) => c[0] === 'op_io_file_signal'), [
    'op_io_file_signal',
    '/tmp/f',
    {},
  ]);
});

await test('fileSignal with encoding is a lazy decoded compute', () => {
  installMock();
  const sig = io.fileSignal('/tmp/f', { encoding: 'utf8' });
  assert.equal(sig.value, 'hi');
});

await test('envSignal binds a native cell to a signal', () => {
  const calls = installMock();
  const sig = io.envSignal('HOME');
  assert.equal(sig.value, 'value');
  assert.deepEqual(calls.find((c) => c[0] === 'op_io_env_signal'), ['op_io_env_signal', 'HOME']);
});

globalThis.core = undefined;
