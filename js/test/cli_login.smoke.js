import { test, assert } from 'test:runner'
import { callback_url, parse_callback, state_of } from '../rt/cli/login-callback.js'
import { authorized_page } from '../rt/cli/login-page.js'

const STATE = 'state-abcdefghijklmnopqrstuv'

await test('callback_url points at the account cli endpoint', () => {
  assert.equal(
    callback_url('containers.hazel.example', 54321, STATE),
    `https://containers.hazel.example/account/cli?port=54321&state=${STATE}`,
  )
})

await test('parse_callback accepts a matching state', () => {
  const url = `http://127.0.0.1:54321/?token=abc123&state=${STATE}&user=alice`
  assert.deepEqual(parse_callback(url, STATE), { ok: true, token: 'abc123', user: 'alice' })
})

await test('parse_callback rejects a wrong state', () => {
  const url = `http://127.0.0.1:54321/?token=abc123&state=other`
  assert.deepEqual(parse_callback(url, STATE), { ok: false, reason: 'state' })
})

await test('parse_callback rejects a missing token', () => {
  const url = `http://127.0.0.1:54321/?state=${STATE}&user=alice`
  assert.deepEqual(parse_callback(url, STATE), { ok: false, reason: 'token' })
})

await test('parse_callback ignores extra query parameters', () => {
  const url = `http://127.0.0.1:54321/?foo=1&token=abc123&state=${STATE}&user=alice&bar=2`
  assert.deepEqual(parse_callback(url, STATE), { ok: true, token: 'abc123', user: 'alice' })
})

await test('parse_callback decodes url-encoded values', () => {
  const url = `http://127.0.0.1:54321/?token=${encodeURIComponent('a b/c+d=')}&state=${STATE}&user=${encodeURIComponent('a@b.example')}`
  assert.deepEqual(parse_callback(url, STATE), { ok: true, token: 'a b/c+d=', user: 'a@b.example' })
})

await test('state_of is long, url-safe and fresh', () => {
  const first = state_of()
  const second = state_of()
  assert.ok(first.length >= 24)
  assert.match(first, /^[A-Za-z0-9_-]+$/)
  assert.ok(first !== second)
})

await test('authorized_page names the user, host and command', () => {
  const page = authorized_page({ host: 'containers.hazel.example', user: 'alice', engine: 'podman' })
  assert.match(page, /alice/)
  assert.match(page, /containers\.hazel\.example/)
  assert.match(page, /podman login --username alice --password-stdin containers\.hazel\.example/)
  assert.match(page, /You can close this tab/)
})

await test('authorized_page escapes interpolated values', () => {
  const page = authorized_page({ host: '<script>alert(1)</script>', user: '"x"&y', engine: 'podman' })
  assert.ok(!page.includes('<script>alert(1)</script>'))
  assert.match(page, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/)
  assert.match(page, /&quot;x&quot;&amp;y/)
})

await test('authorized_page reports the printed token mode', () => {
  const page = authorized_page({ host: 'h.example', user: 'a', engine: 'docker', printed: true })
  assert.match(page, /token is printed in your terminal/)
  assert.match(page, /docker login/)
})
