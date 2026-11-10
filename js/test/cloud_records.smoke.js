import { test, assert } from 'test:runner'
import { remove_zone_record, set_zone_record } from '../rt/cloud/records.js'
import { memoryStore } from '../rt/cloud/store.js'

const SOA = { mname: 'ns1.infra.example', rname: 'hostmaster.example.test', serial: 1, refresh: 3600, retry: 600, expire: 86400, minimum: 60 }

const NODE = { kind: 'node', name: 'node1', spec: { tags: ['@web', '@pr'], addrs: { v4: '10.0.0.1', v6: '::1' } } }
const ZONE = {
  kind: 'zone',
  name: 'example.test',
  spec: { managed: 'cloud', headTtl: 300, soa: SOA, ns: ['ns1.infra.example'], wildcard: '@web', records: [] },
}
const APP = { kind: 'app', name: 'web', spec: { hosts: { '@pr': ['web.example.test'] }, dns: 'address', enabled: true, access: { public: true } } }

const envelope = (record) => ({
  ...record,
  revision: 0,
  pinned: false,
  updated: { at: '2026-10-22T00:00:00Z', by: 'test' },
})

const seeded = async () => {
  const store = memoryStore()
  for (const record of [NODE, ZONE, APP]) await store.put(envelope(record))
  return store
}

const zone_records = async (store) => (await store.get('zone', 'example.test'))?.spec?.records ?? []


await test('a custom record is set on the zone', async () => {
  const store = await seeded()
  const result = await set_zone_record(store, 'example.test', { owner: 'txt.example.test', type: 'TXT', value: 'hello', ttl: 600 })
  assert.equal(result.ok, true)
  assert.deepEqual(await zone_records(store), [{ owner: 'txt.example.test', type: 'TXT', value: 'hello', ttl: 600 }])
})

await test('setting a derived record is refused', async () => {
  const store = await seeded()
  const result = await set_zone_record(store, 'example.test', { owner: 'example.test', type: 'A', value: '10.9.9.9' })
  assert.equal(result.ok, false)
  assert.equal(result.code, 'derived')
  assert.deepEqual(await zone_records(store), [])
})

await test('removing a derived record is refused', async () => {
  const store = await seeded()
  const result = await remove_zone_record(store, 'example.test', 'example.test', 'A')
  assert.equal(result.ok, false)
  assert.equal(result.code, 'derived')
})

await test('a wildcard-covered app host is custom, not derived, and gets a shadow', async () => {
  const store = await seeded()
  const result = await set_zone_record(store, 'example.test', { owner: 'web.example.test', type: 'A', value: '10.0.0.1' })
  assert.equal(result.ok, true)
  assert.equal((await zone_records(store))[0].shadow, true)
})

await test('a custom record is replaced and removed', async () => {
  const store = await seeded()
  await set_zone_record(store, 'example.test', { owner: 'txt.example.test', type: 'TXT', value: 'one' })
  const replaced = await set_zone_record(store, 'example.test', { owner: 'txt.example.test', type: 'TXT', value: 'two' })
  assert.equal(replaced.ok, true)
  assert.deepEqual((await zone_records(store)).map((record) => record.value), ['two'])
  const removed = await remove_zone_record(store, 'example.test', 'txt.example.test', 'TXT')
  assert.equal(removed.ok, true)
  assert.deepEqual(await zone_records(store), [])
})
