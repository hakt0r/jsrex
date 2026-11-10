import { test, assert } from 'test:runner'
import { plan_dns } from '../rt/cloud/derive/index.js'
import { create_apply } from '../rt/cloud/apply/index.js'
import { apply_dns } from '../rt/cloud/apply/dns.js'
import { apply_certs } from '../rt/cloud/apply/certs.js'
import { apply_gate } from '../rt/cloud/apply/gate.js'

const SOA = { mname: 'ns1.infra.example', rname: 'hostmaster.example', serial: 1, refresh: 3600, retry: 600, expire: 86400, minimum: 60 }
const NODE = { kind: 'node', name: 'n', spec: { tags: ['@web', '@pr'], addrs: { v4: '10.0.0.1', v6: '::1' } } }
const ZONE = { kind: 'zone', name: 'example', spec: { managed: 'cloud', headTtl: 300, soa: SOA, ns: ['ns1.infra.example'], records: [] } }
const PATHS = { fixture: 'fixture', backupDir: 'state', backup: 'state/before.json', certPlan: 'certs.json', certRequest: 'sync', gateway: 'gateway.json', authHost: 'auth.example' }

const GATEWAY = { kind: 'gateway', name: 'main', spec: { fallback: 'example.test' } }
const envelope = (record, index) => ({
  ...record,
  revision: index + 1,
  pinned: false,
  updated: { at: '2026-10-22T00:00:00Z', by: 'test' },
})

const memory_io = (seed = {}) => {
  const files = { ...seed }
  return {
    files,
    io: {
      read: async (path) => files[path] ?? '',
      write: async (path, text) => {
        files[path] = text
        return text
      },
      mkdir: async () => undefined,
    },
  }
}

const plan_of = (records = [NODE, ZONE]) => ({ dns: plan_dns(records, []) })


await test('dns apply is a no-op when the compiled zone already matches live', async () => {
  const plan = plan_of()
  const { io } = memory_io({ fixture: plan.dns.text })
  let published = false
  const control = { zone: async () => ({ ok: true, seq: 7, text: plan.dns.text }), publish: async () => ((published = true), { ok: true, seq: 8 }) }
  const report = await apply_dns({ plan, control, io, paths: PATHS })
  assert.equal(report.ok, true)
  assert.equal(report.changed, false)
  assert.equal(report.published, undefined)
  assert.equal(published, false)
})

await test('dns apply backs up the live zone and publishes with --if-seq', async () => {
  const plan = plan_of()
  const live = plan.dns.text.replace('\n', '\n; live drift\n')
  const { io, files } = memory_io({ fixture: plan.dns.text })
  const calls = []
  const control = {
    zone: async () => ({ ok: true, seq: 7, text: live }),
    publish: async (text, options) => {
      calls.push({ text, options })
      return { ok: true, seq: 8 }
    },
  }
  const report = await apply_dns({ plan, control, io, paths: PATHS })
  assert.equal(report.ok, true)
  assert.equal(report.published, true)
  assert.equal(report.seq, 8)
  assert.equal(calls.length, 1)
  assert.equal(calls[0].options.ifSeq, 7)
  assert.deepEqual(JSON.parse(files['state/before.json']).seq, 7)
})

await test('dns apply refuses a compiled zone that drifts from the baseline', async () => {
  const plan = plan_of()
  const { io } = memory_io({ fixture: 'a different zone\n' })
  const control = { zone: async () => ({ ok: true, seq: 7, text: plan.dns.text }) }
  const report = await apply_dns({ plan, control, io, paths: PATHS })
  assert.equal(report.ok, false)
  assert.equal(report.code, 'baseline')
})

await test('dns apply reports an unreachable control plane', async () => {
  const plan = plan_of()
  const { io } = memory_io({ fixture: plan.dns.text })
  const control = { zone: async () => ({ ok: false, message: 'boom' }) }
  const report = await apply_dns({ plan, control, io, paths: PATHS })
  assert.equal(report.ok, false)
  assert.equal(report.code, 'control')
})

await test('dns apply refuses while a zone is not cloud-managed', async () => {
  const plan = plan_of()
  const { io } = memory_io({ fixture: plan.dns.text })
  const control = { zone: async () => ({ ok: true, seq: 7, text: plan.dns.text }) }
  const legacy = [{ ...ZONE, spec: { ...ZONE.spec, managed: 'legacy' } }]
  const report = await apply_dns({ plan, records: legacy, control, io, paths: PATHS })
  assert.equal(report.ok, false)
  assert.equal(report.code, 'unmanaged')
})

await test('certs apply writes the plan and touches the sync request', async () => {
  const certs = [{ kind: 'cert', name: 'example', spec: { challenge: 'http', domains: ['example', 'www.example'] } }]
  const { io, files } = memory_io()
  const report = await apply_certs({ records: certs, plan_certs: (records) => records.map((cert) => cert.spec), io, paths: PATHS })
  assert.equal(report.ok, true)
  assert.equal(report.changed, true)
  assert.deepEqual(JSON.parse(files['certs.json']), [{ challenge: 'http', domains: ['example', 'www.example'] }])
  assert.equal(typeof files.sync, 'string')
})

await test('gate apply posts the derived catalog and access rows once', async () => {
  const plan = {
    gate: {
      catalog: [{ tag: '@union:reader', label: 'Reader', app: 'union', active: true }],
      access: [{ host: 'union.example', app: 'union', scope: '@pr', public: false, require: { any: ['@union:reader'], all: [] } }],
      apps: [{ name: 'union', label: 'Union', icon: '', host: 'union.example', url: 'https://union.example', tags: [], public: false, require: { any: ['@union:reader'], all: [] } }],
    },
  }
  const dispatches = []
  const dispatch = async (request) => {
    dispatches.push({ method: request.method, authorization: request.headers.get('authorization'), body: request.body ? await request.text() : null })
    if (request.method === 'GET') return new Response(JSON.stringify({ catalog: [], access: [], apps: [] }), { status: 200 })
    return new Response('{}', { status: 200 })
  }
  const report = await apply_gate({ plan, dispatch, authHost: 'auth.example', authorization: 'Bearer t' })
  assert.equal(report.ok, true)
  assert.equal(report.written, true)
  assert.deepEqual(dispatches.map((entry) => entry.method), ['GET', 'POST'])
  assert.equal(dispatches[0].authorization, 'Bearer t')
  assert.deepEqual(JSON.parse(dispatches[1].body).access[0].host, 'union.example')
  assert.deepEqual(JSON.parse(dispatches[1].body).apps[0].label, 'Union')
})

await test('gate apply is a no-op when auth already holds the plan', async () => {
  const plan = { gate: { catalog: [], access: [], apps: [] } }
  let posts = 0
  const dispatch = async (request) => {
    if (request.method === 'POST') posts++
    return new Response(JSON.stringify({ catalog: [], access: [], apps: [] }), { status: 200 })
  }
  const report = await apply_gate({ plan, dispatch, authHost: 'auth.example', authorization: 'Bearer t' })
  assert.equal(report.changed, false)
  assert.equal(posts, 0)
})

await test('gateway apply creates the state directory before writing', async () => {
  const created = []
  const { io, files } = memory_io()
  io.mkdir = async (path) => {
    created.push(path)
  }
  const store = {
    list: async () => [NODE, ZONE, GATEWAY].map(envelope),
    revision: async () => 1,
  }
  const apply = create_apply({ store, control: {}, io, paths: PATHS, dispatch: async () => new Response('{}') })
  const report = await apply({ only: ['gateway'] })
  assert.equal(report.ok, true)
  assert.equal(report.gateway.changed, true)
  assert.deepEqual(created, ['state'])
  assert.equal(typeof files['gateway.json'], 'string')
})
