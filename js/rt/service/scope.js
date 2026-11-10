import { Command } from '../process.js'
import { env, mkdir, remove, stat, writeFile } from '../io.js'

const THE_ERROR = (error) => error
const MISSING = () => false
const SYSTEMCTL = (scope) => (scope === 'system' ? ['sudo', 'systemctl'] : ['systemctl', '--user'])
const JOURNAL = (scope) => (scope === 'system' ? ['sudo', 'journalctl'] : ['journalctl', '--user'])

export const unit_dir = (scope = 'user', io = { env }) => {
  if (scope === 'system') return '/etc/systemd/system'
  const home = io.env('HOME')
  if (!home) throw new Error('rt:service: HOME is not set')
  return `${home}/.config/systemd/user`
}

export const unit_path = (name, scope = 'user', io = { env }) =>
  `${unit_dir(scope, io)}/${name}.service`

const output = (args) =>
  new Command(args[0], { args: args.slice(1), stdout: 'piped', stderr: 'piped' }).output()

const detached = (args) =>
  new Command(args[0], {
    args: args.slice(1),
    stdin: 'inherit',
    stdout: 'inherit',
    stderr: 'inherit',
  }).spawn()

export const command = (argv, deps = {}) => (deps.run ?? output)(argv)

const inherit = (argv, deps = {}) => (deps.spawn ?? detached)(argv)

const checked = (argv, deps) =>
  command(argv, deps).then((result) => {
    if (result.success) return result
    const detail = (result.stderr ?? '').trim()
    throw new Error(`${argv.join(' ')} failed${detail ? `: ${detail}` : ''}`)
  })

const systemctl = (scope, argv, deps) => checked([...SYSTEMCTL(scope), ...argv], deps)

const present = (path, io) => io.stat(path, { encoding: 'utf8' }).then(() => true, MISSING)

const privileged = async (path, text, deps) => {
  const tmp = `/tmp/jsrex-service-${Date.now()}.service`
  const io = deps.io ?? { writeFile, remove }
  await io.writeFile(tmp, text)
  await checked(['sudo', 'install', '-m', '644', tmp, path], deps)
  await io.remove(tmp).catch(THE_ERROR)
}

export const write_unit = async (path, text, scope, deps = {}) => {
  const io = deps.io ?? { mkdir, writeFile, env }
  if (scope === 'system') return privileged(path, text, deps)
  await io.mkdir(unit_dir(scope, io))
  await io.writeFile(path, text)
}

export const install = async (spec, text, deps = {}, options = {}) => {
  const path = unit_path(spec.name, spec.scope, deps.io ?? { env })
  await write_unit(path, text, spec.scope, deps)
  await systemctl(spec.scope, ['daemon-reload'], deps)
  if (options.enable !== false) await systemctl(spec.scope, ['enable', `${spec.name}.service`], deps)
  if (options.start) await systemctl(spec.scope, ['restart', `${spec.name}.service`], deps)
  return path
}

export const uninstall = async (spec, deps = {}) => {
  const path = unit_path(spec.name, spec.scope, deps.io ?? { env })
  await command([...SYSTEMCTL(spec.scope), 'disable', '--now', `${spec.name}.service`], deps).catch(THE_ERROR)
  if (spec.scope === 'system') await checked(['sudo', 'rm', '-f', path], deps)
  else await (deps.io ?? { remove }).remove(path).catch(THE_ERROR)
  await systemctl(spec.scope, ['daemon-reload'], deps)
  return path
}

export const installed = (spec, deps = {}) =>
  present(unit_path(spec.name, spec.scope, deps.io ?? { env }), deps.io ?? { stat })

export const verb = (spec, name, deps = {}) => systemctl(spec.scope, [name, `${spec.name}.service`], deps)

export const status_service = (spec, deps = {}) =>
  command([...SYSTEMCTL(spec.scope), 'status', '--no-pager', `${spec.name}.service`], deps)

export const log_stream = (spec, deps = {}) =>
  inherit([...JOURNAL(spec.scope), '-u', `${spec.name}.service`, '-n', '80', '-f'], deps)

export const notify_ready = (deps = {}) =>
  command(['systemd-notify', '--ready'], deps).catch(THE_ERROR)
