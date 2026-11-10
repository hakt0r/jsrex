import { test, assert } from 'test:runner'
import {
  node_credential,
  refresh_node_token,
  refresh_then_retry,
  refreshable,
  should_refresh_token,
  stale_token,
} from '../rt/cli/probe-auth.js'

const failure = (status) => Object.assign(new Error('probe failed: ' + status), { status })

const recorder = (results) => {
  const calls = []
  const run = async (options, deps) => {
    calls.push({ options, deps })
    const result = results[calls.length - 1]
    if (result instanceof Error) throw result
    return result
  }
  return { calls, run }
}


await test('refreshable covers rejected credentials only', () => {
  assert.equal(refreshable(401), true)
  assert.equal(refreshable(403), true)
  assert.equal(refreshable(400), false)
  assert.equal(refreshable(404), false)
  assert.equal(refreshable(500), false)
  assert.equal(refreshable(undefined), false)
})

await test('a node credential excludes explicit tokens and bare endpoints', () => {
  assert.equal(node_credential({ node: 'node1' }), true)
  assert.equal(node_credential({ node: 'node1', token: 't' }), false)
  assert.equal(node_credential({ node: 'node1', tokenFile: '/t' }), false)
  assert.equal(node_credential({ node: 'node1', tokenEnv: 'T' }), false)
  assert.equal(node_credential({ to: 'https://node', token: 't' }), false)
  assert.equal(node_credential({ to: 'https://node' }), false)
})

await test('only stale token results on a node are refreshed', () => {
  assert.equal(stale_token({ code: 'expired' }), true)
  assert.equal(stale_token({ code: 'missing' }), true)
  assert.equal(stale_token({ code: 'scope' }), false)
  assert.equal(should_refresh_token({ node: 'node1' }, { code: 'expired' }), true)
  assert.equal(should_refresh_token({ node: 'node1', token: 't' }, { code: 'expired' }), false)
  assert.equal(should_refresh_token({ to: 'https://node', token: 't' }, { code: 'expired' }), false)
})

await test('refresh_node_token refreshes deploy and suppresses token output', async () => {
  const { calls, run } = recorder([{ ok: true, token: 'new' }])
  const printed = []
  const original = console.log
  console.log = (line) => printed.push(line)
  const result = await refresh_node_token('node1', { token_run: run })
  console.log = original
  assert.equal(result.ok, true)
  assert.equal(calls.length, 1)
  assert.deepEqual(calls[0].options, { verb: 'refresh', node: 'node1', kind: 'deploy' })
  assert.equal(calls[0].deps.print('node1/deploy secret=abc'), undefined)
  assert.deepEqual(printed, [])
})

await test('refresh_node_token mints with the deploy preset when no record exists', async () => {
  const { calls, run } = recorder([{ ok: false, error: 'no deploy token for node1' }, { ok: true, token: 'minted' }])
  const result = await refresh_node_token('node1', { token_run: run })
  assert.equal(result.ok, true)
  assert.deepEqual(calls.map((call) => call.options.verb), ['refresh', 'mint'])
  assert.deepEqual(calls[1].options, { verb: 'mint', node: 'node1', preset: 'deploy' })
})

await test('refresh_node_token propagates a refresh failure without minting', async () => {
  const { calls, run } = recorder([{ ok: false, error: 'ssh exploded' }])
  const result = await refresh_node_token('node1', { token_run: run })
  assert.deepEqual(result, { ok: false, error: 'ssh exploded' })
  assert.equal(calls.length, 1)
})

await test('refresh_node_token turns a thrown runner error into a value', async () => {
  const { run } = recorder([new Error('no ssh')])
  const result = await refresh_node_token('node1', { token_run: run })
  assert.deepEqual(result, { ok: false, error: 'no ssh' })
})

await test('refresh_node_token propagates a mint failure', async () => {
  const { run } = recorder([
    { ok: false, error: 'no deploy token for node1' },
    { ok: false, error: 'node node1 has no ssh' },
  ])
  const result = await refresh_node_token('node1', { token_run: run })
  assert.deepEqual(result, { ok: false, error: 'node node1 has no ssh' })
})

await test('a 401 or 403 retries exactly once after a successful refresh', async () => {
  for (const status of [401, 403]) {
    let attempts = 0
    let refreshes = 0
    const attempt = async () => {
      attempts += 1
      if (attempts === 1) throw failure(status)
      return { ok: true }
    }
    const refresh = async () => {
      refreshes += 1
      return { ok: true }
    }
    const result = await refresh_then_retry({ node: 'node1' }, attempt, refresh)
    assert.deepEqual(result, { ok: true })
    assert.equal(attempts, 2)
    assert.equal(refreshes, 1)
  }
})

await test('the retry never loops past the second attempt', async () => {
  let attempts = 0
  let refreshes = 0
  const attempt = async () => {
    attempts += 1
    throw failure(401)
  }
  const refresh = async () => {
    refreshes += 1
    return { ok: true }
  }
  const result = await refresh_then_retry({ node: 'node1' }, attempt, refresh)
  assert.equal(result.status, 401)
  assert.equal(attempts, 2)
  assert.equal(refreshes, 1)
})

await test('an explicit token or bare endpoint is never refreshed on 401', async () => {
  const creds = [
    { node: 'node1', token: 't' },
    { node: 'node1', tokenEnv: 'T' },
    { to: 'https://node', token: 't' },
  ]
  for (const options of creds) {
    let attempts = 0
    let refreshes = 0
    const attempt = async () => {
      attempts += 1
      throw failure(401)
    }
    const refresh = async () => {
      refreshes += 1
      return { ok: true }
    }
    const result = await refresh_then_retry(options, attempt, refresh)
    assert.equal(result.status, 401)
    assert.equal(attempts, 1)
    assert.equal(refreshes, 0)
  }
})

await test('a non-auth failure is not refreshed', async () => {
  let attempts = 0
  let refreshes = 0
  const attempt = async () => {
    attempts += 1
    throw failure(500)
  }
  const refresh = async () => {
    refreshes += 1
    return { ok: true }
  }
  const result = await refresh_then_retry({ node: 'node1' }, attempt, refresh)
  assert.equal(result.status, 500)
  assert.equal(attempts, 1)
  assert.equal(refreshes, 0)
})

await test('a failed refresh keeps the original error and does not retry', async () => {
  let attempts = 0
  let refreshes = 0
  const attempt = async () => {
    attempts += 1
    throw failure(403)
  }
  const refresh = async () => {
    refreshes += 1
    return { ok: false, error: 'ssh failed' }
  }
  const result = await refresh_then_retry({ node: 'node1' }, attempt, refresh)
  assert.equal(result.status, 403)
  assert.equal(attempts, 1)
  assert.equal(refreshes, 1)
})
