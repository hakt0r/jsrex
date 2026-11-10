// Smoke test for the temporary probes: the incision envelope, the health and
// status reports, and the authenticated probe control plane.

import { test, assert } from 'test:runner'
import { incision } from '../rt/probe/envelope.js'
import { health } from '../rt/probe/health.js'
import { status } from '../rt/probe/status.js'
import { diagnostics } from '../rt/deploy/diagnostics.js'
import { generateDeployKey, signDeployToken } from '../rt/deploy/auth.js'
import { deployServe } from '../rt/deploy/serve.js'
import { router } from '../rt/net/router.js'
import { Response } from '../rt/net/response.js'

const TOKEN = 'secret'

const apps_of = (entries = []) => ({ list: () => entries })

const request = (method, url, { token = TOKEN, kind = 'probe', body = '' } = {}) => ({
  method,
  url,
  headers: {
    get(name) {
      const key = name.toLowerCase()
      if (key === 'authorization') return token === null ? null : 'Bearer ' + token
      if (key === 'x-jsrex-kind') return kind
      return null
    },
  },
  text: async () => body,
})

const plain = (method, url) => ({ method, url, headers: { get: () => null } })

const mounted = () => {
  const routes = router()
  return routes
}

await test('an incision keeps a synchronous response synchronous', async () => {
  const created = incision({ random: () => 'sync', route: () => ({ status: 101 }) })
  const response = created.handler(plain('GET', 'http://node' + created.path))
  assert.equal(typeof response.then, 'undefined')
  assert.equal(response.status, 101)
  assert.equal(created.gone(), true)
})

await test('a mounted probe is not swallowed by an earlier host route', async () => {
  const routes = router().host('*', () => Response.text('landing'))
  const created = incision({ random: () => 'front', route: () => Response.text('probe') })
  created.mount(routes)
  const response = await routes.handler(plain('GET', 'http://node/_probe/front'))
  assert.equal(await response.text(), 'probe')
})

await test('an incision unmounts on the first read', async () => {
  const routes = mounted()
  const created = incision({ random: () => 'once' })
  created.mount(routes)
  const response = await routes.handler(plain('GET', 'http://node' + created.path))
  assert.equal(response.status, 200)
  assert.equal(created.gone(), true)
  assert.equal((await routes.handler(plain('GET', 'http://node' + created.path))).status, 404)
})

await test('health reports each check and picks the status code', async () => {
  const healthy = health({ apps: apps_of([{ host: 'a', ready: true }]), random: () => 'h1' })
  const ok = await healthy.handler(plain('GET', 'http://node/_health/h1'))
  assert.equal(ok.status, 200)
  assert.equal((await ok.json()).status, 'ok')

  const degraded = health({ apps: apps_of([{ host: 'a', ready: false }]), random: () => 'h2' })
  const bad = await degraded.handler(plain('GET', 'http://node/_health/h2'))
  assert.equal(bad.status, 503)
  const report = await bad.json()
  assert.equal(report.ok, false)
  assert.deepEqual(report.failed, ['apps'])
})

await test('status reads the live app table and counters', async () => {
  const metrics = {
    tickCount: { value: 7 },
    connectionCount: { value: 3 },
    inFlightOps: { value: 1 },
    cellCount: { value: 4 },
  }
  const probe = status({
    apps: apps_of([{ host: 'site.example', version: 'v1', entry: 'index.js' }]),
    metrics,
    started: 1_000,
    now: () => 3_000,
    random: () => 's1',
  })
  const response = await probe.handler(plain('GET', 'http://node/_status/s1'))
  const report = await response.json()
  assert.equal(report.uptime, 2_000)
  assert.equal(report.ticks, 7)
  assert.equal(report.connections, 3)
  assert.equal(report.cells, 4)
  assert.deepEqual(report.apps, [{ host: 'site.example', version: 'v1', entry: 'index.js' }])
})

await test('the control plane rejects an unauthenticated probe', async () => {
  const routes = mounted()
  const control = diagnostics({ apps: apps_of(), routes, token: TOKEN })
  const response = await control(request('POST', 'http://node/_deploy', { token: null, body: '{}' }))
  assert.equal(response.status, 401)
})

await test('the control plane mounts one probe and DELETE revokes it', async () => {
  const routes = mounted()
  const control = diagnostics({ apps: apps_of(), routes, token: TOKEN, server: () => ({ bound: true }) })
  const created = await control(
    request('POST', 'http://node/_deploy', { body: JSON.stringify({ probe: 'health', once: false }) }),
  )
  assert.equal(created.status, 200)
  const { path } = await created.json()
  assert.ok(path.startsWith('/_health/'))

  const answered = await routes.handler(plain('GET', 'http://node' + path))
  assert.equal(answered.status, 200)

  const revoked = await control(request('DELETE', 'http://node/_deploy?path=' + encodeURIComponent(path)))
  assert.equal(revoked.status, 204)
  assert.equal(control.list().length, 0)
})

await test('the control plane refuses attach without a live inspector', async () => {
  const routes = mounted()
  const control = diagnostics({ apps: apps_of(), routes, token: TOKEN })
  const response = await control(
    request('POST', 'http://node/_deploy', { body: JSON.stringify({ probe: 'debug' }) }),
  )
  assert.equal(response.status, 501)
})

await test('a signed probe token needs the diag capability', async () => {
  const { privateJwk, publicJwk } = await generateDeployKey()
  const control = diagnostics({ apps: apps_of(), routes: mounted(), keys: [publicJwk] })
  const body = JSON.stringify({ probe: 'status' })
  const bare = await signDeployToken({ privateJwk, scope: ['*'], ttl: 60 })
  const denied = await control(request('POST', 'http://node/_deploy', { token: bare, body }))
  assert.equal(denied.status, 403)
  const allowed_token = await signDeployToken({ privateJwk, scope: ['*'], cap: ['diag'], ttl: 60 })
  const allowed = await control(request('POST', 'http://node/_deploy', { token: allowed_token, body }))
  assert.equal(allowed.status, 200)
})

await test('the deploy handler routes a probe-kind request to diagnostics', async () => {
  const node = await deployServe({
    root: '/tmp/jsrex-probes-smoke',
    memory: true,
    token: TOKEN,
    host: '127.0.0.1',
    port: 0,
    diagnostics: true,
  })
  try {
    const response = await node.deploy(
      request('POST', 'http://node/_deploy', { body: JSON.stringify({ probe: 'status' }) }),
    )
    assert.equal(response.status, 200)
    assert.ok((await response.json()).path.startsWith('/_status/'))
  } finally {
    await node.close()
  }
})

await test('a probe kind header is required', async () => {
  const routes = mounted()
  const control = diagnostics({ apps: apps_of(), routes, token: TOKEN })
  const response = await control(
    request('POST', 'http://node/_deploy', { kind: 'bundle', body: JSON.stringify({ probe: 'status' }) }),
  )
  assert.equal(response.status, 400)
})
