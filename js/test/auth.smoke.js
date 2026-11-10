// Smoke test for the `rt:auth` JS surface.
//
// This process cannot reach Linux-PAM, so the test installs a fake
// `globalThis.core` and checks that the module forwards exactly the documented
// `op_auth_*` arguments and passes values through untouched. The Rust side is
// exercised by `cargo test -p rt-auth` (and `--test live` against the host).
//
// Run: jsrex test js/test/auth.smoke.js

import { test, assert } from 'test:runner'
import { available, closeSession, openSession, SERVICE, verify } from 'rt:auth'

const calls = []

const install = (reply) => {
  calls.length = 0
  globalThis.core = {
    op(name, ...args) {
      calls.push([name, ...args])
      return reply
    },
  }
}

await test('available forwards to op_auth_probe', () => {
  install(true)
  assert.equal(available(), true)
  assert.deepEqual(calls, [['op_auth_probe']])
})

await test('verify forwards service, user and password in that order', async () => {
  install({ ok: true, code: 0, name: 'PAM_SUCCESS', message: 'Success' })
  const result = await verify({ user: 'user1', password: 'hunter2' })
  assert.deepEqual(calls, [['op_auth_verify', SERVICE, 'user1', 'hunter2']])
  assert.equal(result.ok, true)
  assert.equal(result.name, 'PAM_SUCCESS')
})

await test('verify honours an explicit service', async () => {
  install({ ok: false, code: 7, name: 'PAM_AUTH_ERR', message: 'Authentication failure' })
  const result = await verify({ user: 'user1', password: 'wrong', service: 'dominux-greeter' })
  assert.deepEqual(calls, [['op_auth_verify', 'dominux-greeter', 'user1', 'wrong']])
  assert.equal(result.ok, false)
  assert.equal(result.code, 7)
})

await test('openSession defaults tty and display to empty strings', () => {
  install({ ok: true, id: 1, code: 0, name: 'PAM_SUCCESS', message: 'Success', env: [] })
  const opened = openSession({ user: 'user1' })
  assert.deepEqual(calls, [['op_auth_session_open', SERVICE, 'user1', '', '']])
  assert.equal(opened.id, 1)
})

await test('openSession forwards tty and display', () => {
  install({ ok: false, id: 0, code: 4, name: 'PAM_SYSTEM_ERR', message: 'System error', env: [] })
  const opened = openSession({ user: 'user1', service: 'dominux-greeter', tty: '/dev/tty1', display: ':0' })
  assert.deepEqual(calls, [['op_auth_session_open', 'dominux-greeter', 'user1', '/dev/tty1', ':0']])
  assert.equal(opened.ok, false)
  assert.equal(opened.id, 0)
})

await test('closeSession forwards the handle', () => {
  install({ ok: true, code: 0, name: 'PAM_SUCCESS', message: 'Success' })
  closeSession(7)
  assert.deepEqual(calls, [['op_auth_session_close', 7]])
})

await test('without the runtime the module says so', () => {
  globalThis.core = undefined
  assert.throws(() => available(), /needs the jsrex runtime/)
})
