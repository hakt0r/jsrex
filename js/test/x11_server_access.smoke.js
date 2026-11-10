// access — the host list policy that `xhost` controls.

import { test, assert } from 'test:runner'
import {
  HOST_FAMILY,
  add_host,
  create_access,
  peer_allowed,
  remove_host,
  set_access_control,
} from 'rt:x11/server/access.js'

await test('unix clients are local by construction', () => {
  const access = create_access()
  assert.equal(peer_allowed(access, 'unix', ''), true)
})

await test('tcp loopback is allowed while access control is enabled', () => {
  const access = create_access()
  assert.equal(peer_allowed(access, 'tcp', '127.0.0.1'), true)
  assert.equal(peer_allowed(access, 'tcp', '127.8.9.10'), true)
  assert.equal(peer_allowed(access, 'tcp', '::1'), true)
})

await test('a remote tcp host needs an explicit entry', () => {
  const access = create_access()
  assert.equal(peer_allowed(access, 'tcp', '192.0.2.7'), false)
  add_host(access, HOST_FAMILY.Internet, '192.0.2.7')
  assert.equal(peer_allowed(access, 'tcp', '192.0.2.7'), true)
  remove_host(access, HOST_FAMILY.Internet, '192.0.2.7')
  assert.equal(peer_allowed(access, 'tcp', '192.0.2.7'), false)
})

await test('disabling access control admits every host', () => {
  const access = create_access()
  set_access_control(access, false)
  assert.equal(peer_allowed(access, 'tcp', '198.51.100.4'), true)
  set_access_control(access, true)
  assert.equal(peer_allowed(access, 'tcp', '198.51.100.4'), false)
})

await test('entries are deduplicated and local names are case-folded', () => {
  const access = create_access()
  assert.equal(add_host(access, HOST_FAMILY.Local, 'host1.Local'), true)
  assert.equal(add_host(access, HOST_FAMILY.Local, 'host1.local'), false)
  assert.equal(access.hosts.length, 1)
  assert.equal(access.hosts[0].address, 'host1.local')
})
