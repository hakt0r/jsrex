import { test, assert } from 'test:runner'
import { readFile } from 'rt:io'
import { plan_certs, plan_gateway, seed_dns } from '../rt/cloud/derive/index.js'

const fixture = new URL('./fixtures/cloud/dns-prod-seq42.data', import.meta.url)
const live = (await readFile(fixture.pathname, { encoding: 'utf8' })).replace(/\r\n/g, '\n')
const seed = seed_dns(live)

const EXPECTED = [
  { name: 'cloud-wildcard', challenge: 'dns', domains: ['hazel.example', '*.hazel.example', 'apricot.example', '*.apricot.example', 'lemon.example', '*.lemon.example', 'koala.example', '*.koala.example'] },
  { name: 'infra.example', challenge: 'http', domains: ['infra.example', 'www.infra.example'] },
  { name: 'project-i-wildcard', challenge: 'dns', domains: ['indigo.example', '*.indigo.example'] },
]

const CERT_SEED = [
  { kind: 'cert', name: 'cloud-wildcard', spec: { challenge: 'dns', auto: ['hazel.example', 'apricot.example', 'lemon.example', 'koala.example'], domains: [] } },
  { kind: 'cert', name: 'infra.example', spec: { challenge: 'http', auto: [], domains: ['infra.example', 'www.infra.example'] } },
  { kind: 'cert', name: 'project-i-wildcard', spec: { challenge: 'dns', auto: ['indigo.example'], domains: [] } },
]

const app = (name, hosts, enabled = true) => ({ kind: 'app', name, spec: { hosts, enabled } })

const gateway = {
  kind: 'gateway',
  name: 'main',
  spec: {
    fallback: 'hazel.example',
    proxies: [
      { host: 'zeta.hazel.example', target: 'http://127.0.0.1:9081' },
      { host: 'mail.hazel.example', target: 'http://127.0.0.1:9080' },
    ],
    acme: { http: 80, webroot: '/var/www/jsrex/acme' },
  },
}

const normalise = (certs) =>
  certs
    .map(({ name, challenge, domains }) => ({ name, challenge, domains: [...domains].sort() }))
    .sort((left, right) => (left.name < right.name ? -1 : left.name > right.name ? 1 : 0))


await test('the three live cert records produce the expected plan', async () => {
  const planned = plan_certs([...seed.records, ...CERT_SEED])
  assert.ok(Array.isArray(planned))
  assert.deepEqual(normalise(planned), normalise(EXPECTED))
})

await test('an enabled app host joins the auto SAN set; @dv and disabled hosts do not', () => {
  const graph = [
    ...seed.records,
    ...CERT_SEED,
    app('demo', { '@pr': ['demo.hazel.example'], '@dv': ['demo.dv.hazel.example'] }),
    app('parked', { '@pr': ['parked.hazel.example'] }, false),
  ]
  const wildcard = plan_certs(graph).find((cert) => cert.name === 'cloud-wildcard')
  assert.ok(wildcard.domains.includes('demo.hazel.example'))
  assert.ok(!wildcard.domains.includes('demo.dv.hazel.example'))
  assert.ok(!wildcard.domains.includes('parked.hazel.example'))
})

await test('http allows infra.example while dns rejects a non-managed apex', () => {
  const http_cert = { kind: 'cert', name: 'infra.example', spec: { challenge: 'http', auto: [], domains: ['infra.example', 'www.infra.example'] } }
  const allowed = plan_certs([...seed.records, http_cert])
  assert.ok(Array.isArray(allowed))
  assert.deepEqual(allowed.find((cert) => cert.name === 'infra.example').domains, ['infra.example', 'www.infra.example'])
  const dns_cert = { kind: 'cert', name: 'bad-dns', spec: { challenge: 'dns', auto: [], domains: ['infra.example'] } }
  const rejected = plan_certs([...seed.records, dns_cert])
  assert.ok(rejected instanceof Error)
  assert.match(rejected.message, /infra\.example/)
})

await test('plan_gateway copies fallback and proxies and sorts by host', () => {
  const plan = plan_gateway([...seed.records, gateway])
  assert.deepEqual(plan, {
    fallback: 'hazel.example',
    proxies: [
      { host: 'mail.hazel.example', target: 'http://127.0.0.1:9080' },
      { host: 'zeta.hazel.example', target: 'http://127.0.0.1:9081' },
    ],
    acme: { http: 80, webroot: '/var/www/jsrex/acme' },
  })
  assert.equal(plan_gateway(seed.records), null)
})
