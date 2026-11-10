// Smoke test for the `rt:systemd` JS surface.
//
// This process cannot reach systemd, so the test installs a fake
// `globalThis.core` and checks that the module forwards exactly the documented
// `op_systemd_*` arguments — including the newline-separated notify payload,
// the D-Bus member spelling of a power action, and the default interactive
// flag — and passes values through untouched. The Rust side is exercised by
// `cargo test -p rt-systemd` (and its ignored `live_*` tests against the host
// bus).
//
// Run: jsrex test js/test/systemd.smoke.js

import { test, assert } from 'test:runner'
import {
  available,
  can,
  notify,
  power,
  restartUnit,
  sessions,
  startUnit,
  status,
  stopUnit,
  unitProperty,
  units,
} from 'rt:systemd'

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

await test('available forwards to op_systemd_probe', () => {
  install(true)
  assert.equal(available(), true)
  assert.deepEqual(calls, [['op_systemd_probe']])
})

await test('notify sends READY=1 for a readiness report', () => {
  install(undefined)
  notify({ ready: true })
  assert.deepEqual(calls, [['op_systemd_notify', 'READY=1']])
})

await test('notify builds every assignment in wire order', () => {
  install(undefined)
  notify({ ready: true, status: 'serving :8080', stopping: false, watchdog: true, mainPid: 42 })
  const payload = 'READY=1\nSTATUS=serving :8080\nWATCHDOG=1\nMAINPID=42'
  assert.deepEqual(calls, [['op_systemd_notify', payload]])
})

await test('notify sends STOPPING=1 when shutting down', () => {
  install(undefined)
  notify({ stopping: true })
  assert.deepEqual(calls, [['op_systemd_notify', 'STOPPING=1']])
})

await test('notify with nothing to say sends an empty payload', () => {
  install(undefined)
  notify({})
  assert.deepEqual(calls, [['op_systemd_notify', '']])
})

await test('status returns the native snapshot unchanged', () => {
  const reply = { state: 'running', jobs: [{ id: 7, unit: 'cups.service', kind: 'start', state: 'running' }] }
  install(reply)
  assert.equal(status(), reply)
  assert.deepEqual(calls, [['op_systemd_status']])
})

await test('startUnit defaults the mode to replace', () => {
  install('/org/freedesktop/systemd1/job/7')
  const path = startUnit('cups.service')
  assert.deepEqual(calls, [['op_systemd_unit_start', 'cups.service', 'replace']])
  assert.equal(path, '/org/freedesktop/systemd1/job/7')
})

await test('startUnit forwards an explicit mode', () => {
  install('/org/freedesktop/systemd1/job/8')
  startUnit('cups.service', 'fail')
  assert.deepEqual(calls, [['op_systemd_unit_start', 'cups.service', 'fail']])
})

await test('stopUnit forwards unit and mode', () => {
  install('/org/freedesktop/systemd1/job/9')
  stopUnit('cups.service', 'replace-irreversibly')
  assert.deepEqual(calls, [['op_systemd_unit_stop', 'cups.service', 'replace-irreversibly']])
})

await test('restartUnit forwards unit and mode', () => {
  install('/org/freedesktop/systemd1/job/10')
  restartUnit('cups.service')
  assert.deepEqual(calls, [['op_systemd_unit_restart', 'cups.service', 'replace']])
})

await test('units takes no arguments and returns the native reply', () => {
  const reply = {
    units: [
      {
        name: 'cups.service',
        description: 'CUPS Scheduler',
        load: 'loaded',
        active: 'active',
        sub: 'running',
        following: '',
        object: '/org/freedesktop/systemd1/unit/cups_2eservice',
      },
    ],
  }
  install(reply)
  assert.equal(units(), reply)
  assert.deepEqual(calls, [['op_systemd_units']])
})

await test('unitProperty forwards the unit and property and passes the value through', () => {
  install({ ActiveState: 'active', Names: ['cups.service'] })
  const value = unitProperty('cups.service', 'ActiveState')
  assert.deepEqual(calls, [['op_systemd_unit_property', 'cups.service', 'ActiveState']])
  assert.deepEqual(value, { ActiveState: 'active', Names: ['cups.service'] })
})

await test('unitProperty passes a null for an unknown property through', () => {
  install(null)
  assert.equal(unitProperty('cups.service', 'NoSuchProperty'), null)
  assert.deepEqual(calls, [['op_systemd_unit_property', 'cups.service', 'NoSuchProperty']])
})

await test('sessions takes no arguments and returns the native reply', () => {
  const reply = { sessions: [{ id: '7', uid: 1000, user: 'anx', seat: 'seat0', path: '/s' }] }
  install(reply)
  assert.equal(sessions(), reply)
  assert.deepEqual(calls, [['op_systemd_sessions']])
})

await test('can maps each action to its D-Bus member', () => {
  install('yes')
  assert.equal(can('poweroff'), 'yes')
  assert.deepEqual(calls, [['op_systemd_can', 'PowerOff']])

  install('challenge')
  assert.equal(can('reboot'), 'challenge')
  assert.deepEqual(calls, [['op_systemd_can', 'Reboot']])

  install('na')
  assert.equal(can('suspend'), 'na')
  assert.deepEqual(calls, [['op_systemd_can', 'Suspend']])

  install('no')
  assert.equal(can('hibernate'), 'no')
  assert.deepEqual(calls, [['op_systemd_can', 'Hibernate']])
})

await test('power defaults interactive to true', () => {
  install(undefined)
  power('poweroff')
  assert.deepEqual(calls, [['op_systemd_power', 'PowerOff', true]])
})

await test('power forwards an explicit interactive flag', () => {
  install(undefined)
  power('reboot', false)
  assert.deepEqual(calls, [['op_systemd_power', 'Reboot', false]])
})

await test('power forwards every action member', () => {
  install(undefined)
  power('suspend', false)
  power('hibernate', true)
  assert.deepEqual(calls, [
    ['op_systemd_power', 'Suspend', false],
    ['op_systemd_power', 'Hibernate', true],
  ])
})

await test('an unknown power action is rejected before the op runs', () => {
  install(undefined)
  assert.throws(() => power('halt'), /unknown power action "halt"/)
  assert.throws(() => can('PowerOff'), /unknown power action "PowerOff"/)
  assert.deepEqual(calls, [])
})

await test('without the runtime the module says so', () => {
  globalThis.core = undefined
  assert.throws(() => available(), /needs the jsrex runtime/)
})
