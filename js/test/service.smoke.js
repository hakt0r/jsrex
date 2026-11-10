import { test, assert } from 'test:runner'

import { escape_unit_name, exec_line, service, bless, blessed } from '../rt/service.js'
import { render_unit } from '../rt/service/unit.js'

const spec = {
  name: 'rex-demo',
  description: 'a demo service',
  exec: ['/usr/bin/demo', '--flag', 'two words'],
  env: { MODE: 'demo', MOTTO: 'say "hi"' },
  workdir: '/tmp',
  restartPreventExitStatus: [11, 130, 143],
}

const fake = () => {
  const calls = []
  const files = new Map()
  const io = {
    env: (key) => (key === 'HOME' ? '/home/anx' : null),
    mkdir: async (path) => calls.push(['mkdir', path]),
    writeFile: async (path, text) => files.set(path, text),
    remove: async (path) => files.delete(path),
    stat: async (path) => {
      if (!files.has(path)) throw new Error('missing')
      return { size: files.get(path).length }
    },
  }
  const run = async (argv) => {
    calls.push(['run', ...argv])
    return { success: true, stdout: '', stderr: '' }
  }
  return { calls, files, io, run }
}

test('renders the canonical sections', () => {
  const unit = render_unit(spec)
  assert.ok(unit.startsWith('[Unit]\nDescription=a demo service\nAfter=network-online.target'))
  assert.ok(unit.includes('[Service]\nType=simple'))
  assert.ok(unit.includes('WorkingDirectory=/tmp'))
  assert.ok(unit.includes('Environment="MODE=demo"'))
  assert.ok(unit.includes('Environment="MOTTO=say \\"hi\\""'))
  assert.ok(unit.includes('ExecStart=/usr/bin/demo --flag "two words"'))
  assert.ok(unit.includes('Restart=on-failure\nRestartSec=6s'))
  assert.ok(unit.includes('RestartPreventExitStatus=11 130 143'))
  assert.ok(unit.endsWith('[Install]\nWantedBy=default.target\n'))
})

test('notify services get NotifyAccess', () => {
  const unit = render_unit({ ...spec, type: 'notify' })
  assert.ok(unit.includes('Type=notify\nNotifyAccess=all'))
})

test('unit names are validated', () => {
  assert.equal(escape_unit_name('rex-lama-agent'), 'rex-lama-agent')
  assert.throws(() => escape_unit_name('bad name'), /invalid unit name/)
  assert.throws(() => escape_unit_name(''), /invalid unit name/)
})

test('exec arguments escape systemd specifiers and dollars', () => {
  const line = exec_line(['/bin/echo', '100%', '$HOME', 'a"b', 'back\\slash'])
  assert.equal(line, '/bin/echo "100%%" "$$HOME" "a\\"b" "back\\\\slash"')
})

test('install writes the unit and drives systemctl in order', async () => {
  const { calls, files, io, run } = fake()
  const svc = service(spec, { io, run })
  const path = await svc.install()
  assert.equal(path, '/home/anx/.config/systemd/user/rex-demo.service')
  assert.ok(files.get(path).includes('ExecStart=/usr/bin/demo'))
  assert.deepEqual(calls.slice(0, 2), [
    ['mkdir', '/home/anx/.config/systemd/user'],
    ['run', 'systemctl', '--user', 'daemon-reload'],
  ])
  assert.deepEqual(calls[2], ['run', 'systemctl', '--user', 'enable', 'rex-demo.service'])
  assert.equal(calls.length, 3)
  assert.equal(await svc.installed(), true)
})

test('install can start the unit or skip enabling it', async () => {
  const started = fake()
  await service(spec, started).install({ start: true })
  assert.deepEqual(started.calls.at(-1), ['run', 'systemctl', '--user', 'restart', 'rex-demo.service'])

  const bare = fake()
  await service(spec, bare).install({ enable: false })
  assert.equal(bare.calls.filter((call) => call[2] === 'enable').length, 0)
})

test('system scope writes through sudo', async () => {
  const { calls, io, run } = fake()
  const svc = service({ ...spec, scope: 'system', user: 'anx', group: 'anx' }, { io, run })
  assert.equal(svc.path(), '/etc/systemd/system/rex-demo.service')
  const unit = svc.unit()
  assert.ok(unit.includes('User=anx\nGroup=anx'))
  await svc.install()
  assert.ok(calls.some((call) => call[0] === 'run' && call[1] === 'sudo' && call[2] === 'install'))
  assert.ok(calls.some((call) => call.includes('/etc/systemd/system/rex-demo.service')))
  assert.ok(calls.some((call) => call.join(' ') === 'run sudo systemctl daemon-reload'))
  assert.ok(calls.some((call) => call.join(' ') === 'run sudo systemctl enable rex-demo.service'))
})

test('requirements and capabilities render', () => {
  const unit = render_unit({
    ...spec,
    requires: ['rex-lama-unsloth.service'],
    capabilities: ['CAP_NET_BIND_SERVICE'],
  })
  assert.ok(unit.includes('Requires=rex-lama-unsloth.service'))
  assert.ok(unit.includes('AmbientCapabilities=CAP_NET_BIND_SERVICE'))
})

test('a spec without exec is rejected at render time', () => {
  assert.throws(() => render_unit({ name: 'rex-empty' }), /exec is required/)
})

test('bless sets the bind capability through sudo', async () => {
  const calls = []
  const deps = {
    helper: null,
    realpath: (path) => path,
    run: async (argv) => {
      calls.push(argv)
      return { success: true }
    },
  }
  const result = await bless({ binary: '/usr/local/bin/jsrex' }, deps)
  assert.equal(result.capability, 'cap_net_bind_service')
  assert.deepEqual(calls[0], ['sudo', 'setcap', 'cap_net_bind_service=+ep', '/usr/local/bin/jsrex'])
})

test('bless resolves a symlink before setcap', async () => {
  const calls = []
  const deps = {
    helper: null,
    realpath: async () => '/opt/real/jsrex',
    run: async (argv) => {
      calls.push(argv)
      return { success: true }
    },
  }
  const result = await bless({ binary: '/usr/local/bin/jsrex' }, deps)
  assert.equal(result.binary, '/opt/real/jsrex')
  assert.deepEqual(calls[0], ['sudo', 'setcap', 'cap_net_bind_service=+ep', '/opt/real/jsrex'])
})

test('bless prefers the suid helper when it is installed', async () => {
  const calls = []
  const deps = {
    helper: '/usr/local/libexec/jsrex-bless',
    realpath: (path) => path,
    run: async (argv) => {
      calls.push(argv)
      return { success: true }
    },
  }
  const result = await bless({ binary: '/x/jsrex' }, deps)
  assert.equal(result.helper, '/usr/local/libexec/jsrex-bless')
  assert.deepEqual(calls[0], ['/usr/local/libexec/jsrex-bless', 'add', '/x/jsrex'])
})

test('blessed reads getcap', async () => {
  const deps = {
    realpath: (path) => path,
    output: async () => ({ success: true, stdout: '/x cap_net_bind_service=ep\n' }),
  }
  assert.equal(await blessed({ binary: '/x' }, deps), true)
  const absent = {
    realpath: (path) => path,
    output: async () => ({ success: true, stdout: '/x\n' }),
  }
  assert.equal(await blessed({ binary: '/x' }, absent), false)
})
