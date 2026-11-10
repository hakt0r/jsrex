import { test, assert } from 'test:runner'
import { readFile } from 'rt:io'
import { compile_dns, explicit_records_from_zone, plan_dns, preserve_ephemeral, seed_dns } from '../rt/cloud/derive/index.js'

const fixture = new URL('./fixtures/cloud/dns-prod-seq42.data', import.meta.url)
const live = (await readFile(fixture.pathname, { encoding: 'utf8' })).replace(/\r\n/g, '\n')

const WEB = {
  kind: 'node',
  name: 'node1',
  spec: { tags: ['@web', '@pr'], addrs: { v4: '203.0.113.10', v6: '2001:db8::1' } },
}

const SOA = {
  mname: 'ns1.infra.example',
  rname: 'hostmaster.hazel.example',
  serial: 6,
  refresh: 3600,
  retry: 600,
  expire: 86400,
  minimum: 60,
}

const zone = (apex, records = []) => ({
  kind: 'zone',
  name: apex,
  spec: { managed: 'cloud', headTtl: 300, soa: SOA, ns: ['ns1.infra.example', 'ns2.infra.example'], records },
})


await test('seed compiles back to the live zone byte-for-byte', () => {
  const seed = seed_dns(live)
  assert.equal(seed.hosts.length, 0)
  assert.equal(compile_dns(seed.records, []), live)
})

await test('app hosts derive address lines for the node scopes only', () => {
  const app = {
    kind: 'app',
    name: 'auth',
    spec: { hosts: { '@pr': ['auth.hazel.example'], '@dv': ['auth.dv.hazel.example'] }, dns: 'address', enabled: true },
  }
  const hosts = [{ host: 'auth.hazel.example', app: 'auth', scope: '@pr' }]
  const plan = plan_dns([WEB, zone('hazel.example'), app], hosts)
  assert.match(plan.text, /^= auth\.hazel\.example:203\.0\.113\.10:43200$/m)
  assert.doesNotMatch(plan.text, /auth\.dv\.hazel\.example/)
  const line = plan.lines.find((candidate) => candidate.owner === 'auth.hazel.example')
  assert.deepEqual(
    { origin: line.origin, source: line.source, locked: line.locked },
    { origin: 'derived', source: 'app:auth', locked: true },
  )
})

await test('explicit records round-trip out of a compiled zone', () => {
  const seed = seed_dns(live)
  const single = seed.records.filter((record) => record.kind !== 'zone' || record.name === 'hazel.example')
  const derived = plan_dns(single, []).lines.filter((line) => line.origin === 'derived').map((line) => line.line)
  const records = explicit_records_from_zone(live, 'hazel.example', derived)
  const replaced = seed.records.map((record) =>
    record.kind === 'zone' && record.name === 'hazel.example' ? { ...record, spec: { ...record.spec, records } } : record
  )
  assert.equal(compile_dns(replaced, []), live)
})

await test('a zone wildcard suppresses redundant app-host addresses', () => {
  const app = {
    kind: 'app',
    name: 'union',
    spec: { hosts: { '@pr': ['union.hazel.example'] }, dns: 'address', enabled: true },
  }
  const wildcard_zone = {
    kind: 'zone',
    name: 'hazel.example',
    spec: { managed: 'cloud', headTtl: 300, soa: SOA, ns: ['ns1.infra.example', 'ns2.infra.example'], wildcard: '@web', records: [] },
  }
  const plan = plan_dns([WEB, wildcard_zone, app], [{ host: 'union.hazel.example', app: 'union', scope: '@pr' }])
  assert.doesNotMatch(plan.text, /union\.hazel\.example/)
  assert.match(plan.text, /^\+ \*\.hazel\.example:203\.0\.113\.10:43200$/m)
  assert.match(plan.text, /^= hazel\.example:203\.0\.113\.10:43200$/m)
})

await test('an alias host points at the materialised primary, never a @dv host', () => {
  const app = {
    kind: 'app',
    name: 'alpha',
    spec: { hosts: { '@pr': ['a.example', 'b.example'], '@dv': ['a.dv.example'] }, dns: 'alias', enabled: true },
  }
  const hosts = [
    { host: 'a.example', app: 'alpha', scope: '@pr' },
    { host: 'b.example', app: 'alpha', scope: '@pr' },
    { host: 'a.dv.example', app: 'alpha', scope: '@dv' },
  ]
  const plan = plan_dns([WEB, zone('example'), app], hosts)
  assert.match(plan.text, /^C b\.example:a\.example:43200$/m)
  assert.doesNotMatch(plan.text, /C b\.example:a\.dv\.example/)
  assert.match(plan.text, /^= a\.example:203\.0\.113\.10:43200$/m)
  assert.equal(plan.errors.length, 0)
})

await test('an alias with only the @dv host materialised emits no CNAME and reports an error', () => {
  const app = {
    kind: 'app',
    name: 'alpha',
    spec: { hosts: { '@pr': ['a.example', 'b.example'], '@dv': ['a.dv.example'] }, dns: 'alias', enabled: true },
  }
  const hosts = [
    { host: 'a.dv.example', app: 'alpha', scope: '@dv' },
    { host: 'b.example', app: 'alpha', scope: '@pr' },
  ]
  const plan = plan_dns([WEB, zone('example'), app], hosts)
  assert.doesNotMatch(plan.text, /^C /m)
  assert.equal(plan.errors.length, 1)
  assert.match(plan.errors[0].message, /no materialised primary host/)
})

await test('an alias primary follows the fixed @pr, @st, @dv scope order', () => {
  const app = {
    kind: 'app',
    name: 'beta',
    spec: { hosts: { '@dv': ['a.dv.example'], '@pr': ['a.example', 'b.example'] }, dns: 'alias', enabled: true },
  }
  const hosts = [
    { host: 'a.dv.example', app: 'beta', scope: '@dv' },
    { host: 'a.example', app: 'beta', scope: '@pr' },
    { host: 'b.example', app: 'beta', scope: '@pr' },
  ]
  const plan = plan_dns([WEB, zone('example'), app], hosts)
  assert.match(plan.text, /^C b\.example:a\.example:43200$/m)
  assert.doesNotMatch(plan.text, /C b\.example:a\.dv\.example/)
  assert.equal(plan.errors.length, 0)
})

await test('an explicit shadow suppresses the derived line and stays editable', () => {
  const explicit = { owner: 'hazel.example', type: 'A', value: '203.0.113.9', ttl: 43200, ptr: false, shadow: true }
  const plan = plan_dns([WEB, zone('hazel.example', [explicit])], [])
  assert.match(plan.text, /^= hazel\.example:203\.0\.113\.9:43200$/m)
  assert.doesNotMatch(plan.text, /^= hazel\.example:203\.0\.113\.10/m)
  const line = plan.lines.find((candidate) => candidate.owner === 'hazel.example' && candidate.type === 'A')
  assert.equal(line.origin, 'explicit')
  assert.equal(line.locked, false)
  assert.ok(plan.lines.filter((candidate) => candidate.origin === 'derived').every((candidate) => candidate.locked))
})

await test('preserve_ephemeral is a no-op when nothing is ephemeral', () => {
  const compiled = compile_dns([WEB, zone('example')], [])
  const result = preserve_ephemeral(compiled, compiled)
  assert.equal(result.text, compiled)
  assert.equal(result.preserved, 0)
})

await test('preserve_ephemeral keeps an in-flight ACME TXT line', () => {
  const compiled = compile_dns([zone('example.')], [])
  const challenge = "' _acme-challenge.example.:dns-01-token:60"
  const { text, preserved } = preserve_ephemeral(compiled, `${compiled}${challenge}\n`)
  assert.ok(text.includes(challenge))
  assert.equal(preserved, 1)
})

await test('an unshadowed collision is reported, not silently emitted', () => {
  const explicit = { owner: 'hazel.example', type: 'A', value: '203.0.113.9', ttl: 43200, ptr: false }
  const plan = plan_dns([WEB, zone('hazel.example', [explicit])], [])
  assert.equal(plan.errors.length, 1)
  assert.match(plan.errors[0].message, /collision/)
  assert.equal(plan.text.split('\n').filter((line) => line === '= hazel.example:203.0.113.9:43200').length, 1)
  assert.doesNotMatch(plan.text, /^= hazel\.example:203\.0\.113\.10/m)
})
