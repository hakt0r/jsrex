import { test, assert } from 'test:runner'
import { createStore } from '../rt/cloud/store.js'

const encoder = new TextEncoder()

const fake_cell = () => {
  const data = new Map()
  let sequence = 0
  return {
    seq: () => sequence,
    get: async (key) => data.get(String(key)) ?? null,
    put: async (key, value) => {
      data.set(String(key), encoder.encode(String(value)))
    },
    delete: async (key) => {
      data.delete(String(key))
    },
    scan: async (prefix = '') =>
      [...data.entries()]
        .filter(([key]) => key.startsWith(String(prefix)))
        .map(([key, value]) => [encoder.encode(key), value]),
    commit: async () => {
      sequence += 1
      return { seq: sequence }
    },
  }
}

const node = () => ({
  kind: 'node',
  name: 'n',
  revision: 1,
  pinned: false,
  updated: { at: '2026-10-22T00:00:00Z', by: 'test' },
  spec: { tags: ['@pr'], addrs: { v4: '10.0.0.1' } },
})


await test('a store reloads when another writer moves the cell', async () => {
  const cell = fake_cell()
  const store = createStore({ cell })
  assert.deepEqual(await store.list(), [])
  await cell.put('node:n', JSON.stringify(node()))
  await cell.put('meta:revision', '1')
  await cell.commit()
  const records = await store.list()
  assert.equal(records.length, 1)
  assert.equal(records[0].name, 'n')
  assert.equal(await store.revision(), 1)
})
