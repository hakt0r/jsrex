import { test, assert } from 'test:runner'
import { cells } from '../rt/cells.js'


const EXPIRES_AT = 1_700_000_000_000
const lease_reply = (owner, epoch, ttl) => ({
  owner,
  epoch,
  ttl,
  expires_in: ttl,
  expiresAt: EXPIRES_AT,
  seq: 1,
  cv: 1,
})

function installMock() {
  const calls = []
  let current = null
  let live = false
  globalThis.core = {
    op(name, ...args) {
      calls.push([name, ...args])
      switch (name) {
        case 'op_cell_open':
          if (args[5] && live) throw new Error('rt-cells: cell space/acme is already open in this process')
          live = true
          return { handle: 1, seq: 0, cv: 0, epoch: 0 }
        case 'op_cell_close':
          live = false
          return undefined
        case 'op_cell_stat':
          if (!live) return null
          return {
            class: args[0],
            id: args[1],
            engine: 'kv',
            dir: `/state/cells/${args[0]}/${args[1]}`,
            size: 4096,
            seq: 0,
            cv: 0,
            epoch: 0,
            openHandles: 1,
            lockedBy: 4242,
            owner: null,
            quarantined: null,
            poisoned: null,
          }
        case 'op_cell_scan_page':
          return { rows: [[Uint8Array.of(97), Uint8Array.of(49)]], next: Uint8Array.of(98) }
        case 'op_cell_destroy':
          return { token: '1700000000000-1', class: args[0], id: args[1], at: 1700000000000, dir: '/state/cells/.trash/1700000000000-1/cell' }
        case 'op_cell_restore':
          return { class: 'space', id: 'acme', dir: '/state/cells/space/acme' }
        case 'op_cell_trash':
          return [{ token: '1700000000000-1', class: 'space', id: 'acme', at: 1700000000000, size: 4096 }]
        case 'op_cell_list':
          return [
            {
              class: 'space',
              id: 'acme',
              classDir: 'space',
              idDir: 'acme',
              engine: 'kv',
              dir: '/state/cells/space/acme',
              size: 4096,
              modified: 1700000000000,
              seq: 1,
              cv: 1,
              epoch: 0,
              openHandles: 0,
              lockedBy: null,
              owner: null,
              quarantined: null,
              poisoned: null,
              legacy: false,
            },
          ]
        case 'op_cell_purge':
          return { purged: [{ token: '1700000000000-1', class: 'space', id: 'acme', at: 1700000000000, size: 4096 }], bytes: 4096, kept: 0 }
        case 'op_cell_apply_path':
          return { seq: 4, cv: 4, applied: 2, epoch: 0 }
        case 'op_cell_replace_snapshot':
          return { seq: 6, cv: 6, applied: 0, epoch: 0 }
        case 'op_cell_history':
          return {
            commits: [
              {
                seq: 1,
                cv: 1,
                ops: [
                  { key: Uint8Array.of(107, 49), size: 3 },
                  { key: Uint8Array.of(107, 50), deleted: true },
                ],
              },
            ],
            floor: 0,
            seq: 1,
          }
        case 'op_cell_lease': {
          current = lease_reply(args[1], 1, args[2])
          return current
        }
        case 'op_cell_renew':
          return lease_reply(args[1], Number(args[2]), args[3])
        case 'op_cell_release':
          current = null
          return { seq: 2, cv: 2 }
        case 'op_cell_owner':
          return current
        case 'op_cell_commit':
          return { seq: 1, cv: 1, added: [], updated: [], removed: [] }
        case 'op_cell_sql_batch':
          return { seq: 2, cv: 2, added: [], updated: [], removed: [] }
        case 'op_cell_sql_query':
          return { columns: ['id', 'name', 'blob'], rows: [[1, 'a', [1, 2, 3]]], truncated: args[4] > 0 }
        case 'op_cell_sql_migrate':
          return { version: args[3].at(-1)?.version ?? 0, seq: 1, cv: 1 }
        case 'op_cell_quarantine':
          return undefined
        case 'op_cell_quarantined':
          return 7
        default:
          throw new Error(`unexpected op ${name}`)
      }
    },
  }
  return calls
}

await test('lease routes to the op and tracks the epoch', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })
  assert.equal(cell.epoch, 0)

  const lease = await cell.lease({ owner: 'node-a', ttl: 5000 })
  assert.deepEqual(calls.at(-1), ['op_cell_lease', 1, 'node-a', 5000])
  assert.equal(lease.epoch, 1)
  assert.equal(lease.expiresAt, EXPIRES_AT)
  assert.equal(cell.epoch, 1)
})

await test('renew keeps the epoch and sends it as a bigint', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })
  const lease = await cell.lease({ owner: 'node-a', ttl: 5000 })
  const renewed = await cell.renew(lease)

  assert.deepEqual(calls.at(-1), ['op_cell_renew', 1, 'node-a', 1n, 5000])
  assert.equal(renewed.epoch, lease.epoch)
  assert.equal(cell.epoch, renewed.epoch)
})

await test('owner reflects the live lease and release clears it', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })
  const lease = await cell.lease({ owner: 'node-a', ttl: 5000 })

  assert.equal((await cell.owner()).owner, 'node-a')
  await cell.release(lease)
  assert.deepEqual(calls.at(-1), ['op_cell_release', 1, 'node-a', 1n])
  assert.equal(await cell.owner(), null)
})

await test('fenced open sends fenced as the fourth argument', async () => {
  const calls = installMock()
  await cells.open({ class: 'space', id: 'acme', fenced: true })

  assert.deepEqual(calls[0], ['op_cell_open', 'space', 'acme', false, true, 'kv', false])
})

await test('commit sends the tracked owner and epoch', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })
  await cell.lease({ owner: 'node-a', ttl: 1000 })
  await cell.commit()

  assert.deepEqual(calls.at(-1), ['op_cell_commit', 1, 'node-a', 1n])
})

await test('commit sends an empty owner after release', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })
  const lease = await cell.lease({ owner: 'node-a', ttl: 1000 })
  await cell.release(lease)
  await cell.commit()

  assert.deepEqual(calls.at(-1), ['op_cell_commit', 1, '', 1n])
})

await test('sql open selects the engine and runs migrations when unfenced', async () => {
  const calls = installMock()
  const cell = await cells.open({
    class: 'space',
    id: 'acme',
    engine: 'sql',
    migrations: [{ version: 1, sql: 'create table t (id integer primary key)' }],
  })

  assert.equal(cell.engine, 'sql')
  assert.deepEqual(calls[0], ['op_cell_open', 'space', 'acme', false, false, 'sql', false])
  assert.deepEqual(calls[1].slice(0, 4), ['op_cell_sql_migrate', 1, '', 0n])
  assert.equal(calls[1][4][0].version, 1)
  assert.equal(cell.seq, 1)
})

await test('sql migrations wait for the lease when fenced', async () => {
  const calls = installMock()
  const cell = await cells.open({
    class: 'space',
    id: 'acme',
    engine: 'sql',
    fenced: true,
    migrations: [{ version: 1, sql: 'create table t (id integer primary key)' }],
  })

  assert.equal(calls.length, 1)
  await cell.lease({ owner: 'node-a', ttl: 1000 })
  assert.equal(calls.at(-1)[0], 'op_cell_sql_migrate')
  assert.deepEqual(calls.at(-1).slice(1, 4), [1, 'node-a', 1n])
})

await test('sql query encodes params and decodes blobs', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme', engine: 'sql' })
  const rows = await cell.query('select * from t where id = ? and name = ? and b = ?', [
    1,
    'a',
    new Uint8Array([1, 2, 3]),
  ])

  const last = calls.at(-1)
  assert.equal(last[2], 'select * from t where id = ? and name = ? and b = ?')
  assert.deepEqual(last[3], [1, 'a', [1, 2, 3]])
  assert.deepEqual(rows.columns, ['id', 'name', 'blob'])
  assert.ok(rows.rows[0][2] instanceof Uint8Array)
})

await test('sql batch sends the tracked owner and epoch', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme', engine: 'sql', fenced: true })
  await cell.lease({ owner: 'node-a', ttl: 1000 })
  const commit = await cell.batch([{ sql: 'insert into t (id) values (?)', params: [1] }])

  const last = calls.at(-1)
  assert.deepEqual(last.slice(0, 4), ['op_cell_sql_batch', 1, 'node-a', 1n])
  assert.deepEqual(last[4], [{ sql: 'insert into t (id) values (?)', params: [1] }])
  assert.equal(commit.cv, 2)
  assert.equal(cell.cv.value, 2)
})

await test('quarantine routes to the op without closing the cell', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })
  await cell.quarantine(9)

  assert.deepEqual(calls.at(-1), ['op_cell_quarantine', 1, 9n])
  assert.equal(await cell.quarantined(), 7)
})

await test('exclusive open refuses a live handle and succeeds after close', async () => {
  const calls = installMock()
  const first = await cells.open({ class: 'space', id: 'acme', exclusive: true })

  assert.deepEqual(calls[0], ['op_cell_open', 'space', 'acme', false, false, 'kv', true])
  await assert.rejects(cells.open({ class: 'space', id: 'acme', exclusive: true }), /already open/)

  await first.close()
  const second = await cells.open({ class: 'space', id: 'acme', exclusive: true })
  assert.equal(second.engine, 'kv')
})

await test('stat inspects without opening and reports live handles', async () => {
  const calls = installMock()

  assert.equal(await cells.stat('space', 'ghost'), null)
  assert.deepEqual(calls.at(-1), ['op_cell_stat', 'space', 'ghost'])
  assert.ok(!calls.some(([name]) => name === 'op_cell_open'))

  const cell = await cells.open({ class: 'space', id: 'acme' })
  const info = await cells.stat('space', 'acme')
  assert.equal(info.openHandles, 1)
  assert.equal(info.lockedBy, 4242)
  assert.equal(info.engine, 'kv')
  await cell.close()
})

await test('scanPage encodes after as bytes and returns next as bytes', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })
  const page = await cell.scanPage('story:', 'a', 2)

  const last = calls.at(-1)
  assert.equal(last[0], 'op_cell_scan_page')
  assert.deepEqual(Array.from(last[2]), [115, 116, 111, 114, 121, 58])
  assert.deepEqual(Array.from(last[3]), [97])
  assert.equal(last[4], 2)
  assert.ok(page.next instanceof Uint8Array)
  assert.deepEqual(Array.from(page.next), [98])
})

await test('readOnly and limit reach the op and truncated is decoded', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme', engine: 'sql' })
  const rows = await cell.query('select * from t', [], { readOnly: true, limit: 5 })

  const last = calls.at(-1)
  assert.equal(last[0], 'op_cell_sql_query')
  assert.equal(last[2], 'select * from t')
  assert.deepEqual(last[3], [])
  assert.equal(last[4], true)
  assert.equal(last[5], 5)
  assert.equal(rows.truncated, true)
})

await test('destroy, restore and trash map onto their ops', async () => {
  const calls = installMock()

  const trashed = await cells.destroy('space', 'acme')
  assert.deepEqual(calls.at(-1), ['op_cell_destroy', 'space', 'acme'])
  assert.equal(trashed.token, '1700000000000-1')
  assert.equal(trashed.at, 1700000000000)

  const restored = await cells.restore(trashed.token)
  assert.deepEqual(calls.at(-1), ['op_cell_restore', '1700000000000-1'])
  assert.equal(restored.dir, '/state/cells/space/acme')

  const entries = await cells.trash()
  assert.deepEqual(calls.at(-1), ['op_cell_trash'])
  assert.equal(entries[0].size, 4096)
  assert.equal(entries[0].token, '1700000000000-1')
})

await test('list and purge map onto their ops', async () => {
  const calls = installMock()

  const rows = await cells.list()
  assert.deepEqual(calls.at(-1), ['op_cell_list'])
  assert.equal(rows[0].class, 'space')
  assert.equal(rows[0].openHandles, 0)

  const by_token = await cells.purge({ token: '1700000000000-1' })
  assert.deepEqual(calls.at(-1), ['op_cell_purge', '1700000000000-1', 0])
  assert.equal(by_token.kept, 0)

  const before = await cells.purge({ before: 1700000000000 })
  assert.deepEqual(calls.at(-1), ['op_cell_purge', '', 1700000000000])
  assert.equal(before.bytes, 4096)

  await cells.purge()
  assert.deepEqual(calls.at(-1), ['op_cell_purge', '', 0])
})

await test('applyFile sends the path and tracks the applied counters', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })

  const applied = await cell.applyFile('/state/uploads/segment.bin')
  assert.deepEqual(calls.at(-1), ['op_cell_apply_path', 1, '/state/uploads/segment.bin'])
  assert.equal(applied.seq, 4)
  assert.equal(cell.seq, 4)
  assert.equal(cell.cv.value, 4)
})

await test('replaceSnapshot sends bytes and the expected seq', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })

  const applied = await cell.replaceSnapshot(Uint8Array.of(1, 2, 3), 5)
  const last = calls.at(-1)
  assert.equal(last[0], 'op_cell_replace_snapshot')
  assert.deepEqual(Array.from(last[2]), [1, 2, 3])
  assert.equal(last[3], 5n)
  assert.equal(applied.seq, 6)
  assert.equal(cell.seq, 6)
})

await test('history sends from and limit and decodes key text and deletes', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })

  const history = await cell.history(5, 50)
  assert.deepEqual(calls.at(-1), ['op_cell_history', 1, 5n, 50])
  assert.deepEqual(history.commits[0].ops[0], { key: 'k1', size: 3 })
  assert.deepEqual(history.commits[0].ops[1], { key: 'k2', deleted: true })
  assert.equal(history.commits[0].seq, 1)
  assert.equal(history.floor, 0)
  assert.equal(history.seq, 1)
})

await test('history defaults to from zero and a limit of 100', async () => {
  const calls = installMock()
  const cell = await cells.open({ class: 'space', id: 'acme' })

  await cell.history()
  assert.deepEqual(calls.at(-1), ['op_cell_history', 1, 0n, 100])
})

globalThis.core = undefined
