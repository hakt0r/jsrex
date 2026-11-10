import { Command } from '../process.js'

const SSH = ['-o', 'BatchMode=yes']
const TEXT = { encoding: 'utf-8' }
const the_error = (error) => error

const truthy = (value) => value === true || value === 'true'
const shq = (value) => "'" + String(value).replace(/'/g, "'\\''") + "'"

export const sha256_file = async (path) => {
  const result = await new Command('sha256sum', { args: [path], stdout: TEXT, stderr: TEXT }).output().catch(the_error)
  if (result instanceof Error || !result.success) throw new Error('deploy engine: cannot hash ' + path)
  return result.stdout.trim().split(/\s+/)[0]
}

export const install_target = async (target, artifact, options = {}) => {
  const bin = target.runtime.bin
  const sha = await sha256_file(artifact).catch(the_error)
  if (sha instanceof Error) return failed(sha)
  const remote = await remote_sha(target.ssh, bin)
  if (remote === sha && !truthy(options.force)) return { status: 'current', sha }
  const copied = await scp_artifact(artifact, target.ssh, bin)
  if (copied instanceof Error) return failed(copied)
  const uid = target.runtime.scope === 'user' ? await remote_uid(target.ssh) : null
  if (uid instanceof Error) return failed(uid)
  const modules = await stage_modules(artifact, target.ssh, bin)
  if (modules instanceof Error) return failed(modules)
  const script = install_script(target, { shortref: options.shortref ?? 'previous', uid, modules })
  const ran = await ssh(target.ssh, script).catch(the_error)
  if (ran instanceof Error) return failed(ran)
  if (!ran.success) return failed(new Error(ran.stderr.trim() || 'install script failed'))
  const after = await remote_sha(target.ssh, bin)
  if (after !== sha) return failed(new Error('installed binary does not match'))
  return { status: 'deployed', sha }
}

const remote_sha = async (host, bin) => {
  const result = await ssh(host, 'sha256sum ' + shq(bin) + " 2>/dev/null | cut -d' ' -f1").catch(the_error)
  if (result instanceof Error || !result.success) return ''
  return result.stdout.trim()
}

const remote_uid = async (host) => {
  const result = await ssh(host, 'id -u').catch(the_error)
  if (result instanceof Error || !result.success) return as_error('cannot resolve remote uid')
  return result.stdout.trim()
}

const scp_artifact = async (artifact, host, bin) => {
  const args = ['-q', artifact, host + ':' + bin + '.new']
  const child = new Command('scp', { args, stdout: 'inherit', stderr: 'inherit' }).spawn()
  const result = await child.status.catch(the_error)
  return result instanceof Error || !result.success ? as_error('scp failed') : null
}

const stage_modules = async (artifact, host, bin) => {
  const staged = artifact + '.modules'
  const root = staged + '/modules'
  const exists = await new Command('sh', { args: ['-c', 'test -d ' + shq(root)] }).status().catch(the_error)
  if (exists instanceof Error || !exists.success) return null
  const tar = artifact + '.modules.tar.gz'
  const made = await new Command('tar', { args: ['-czf', tar, '-C', root, '.'] }).status().catch(the_error)
  if (made instanceof Error || !made.success) return as_error('cannot archive modules')
  const remote = bin + '.modules.tar.gz'
  const args = ['-q', tar, host + ':' + remote]
  const child = new Command('scp', { args, stdout: 'inherit', stderr: 'inherit' }).spawn()
  const copied = await child.status.catch(the_error)
  if (copied instanceof Error || !copied.success) return as_error('scp of modules failed')
  return remote
}

const ssh = (host, script) => new Command('ssh', { args: [...SSH, host, script], stdout: TEXT, stderr: TEXT }).output()

const install_script = (target, { shortref, uid, modules }) => {
  const { bin, unit, owner, caps } = target.runtime
  const ctl = uid === null ? 'systemctl' : 'systemctl --user'
  return [
    'set -eu',
    ...runtime_env(uid),
    ctl + ' stop ' + shq(unit),
    'if [ -f ' + shq(bin) + ' ]; then cp -a ' + shq(bin) + ' ' + shq(bin + '.pre-' + shortref) + '; fi',
    ...owner_line(owner, bin + '.new'),
    'if [ ! -d ' + shq(bin_dir(bin)) + ' ]; then mkdir -p ' + shq(bin_dir(bin)) + '; fi',
    'chmod 755 ' + shq(bin + '.new'),
    'mv ' + shq(bin + '.new') + ' ' + shq(bin),
    ...modules_line(bin, modules, owner),
    ...caps_line(caps, bin),
    ctl + ' start ' + shq(unit),
    ctl + ' is-active ' + shq(unit),
  ].join('\n')
}

const modules_line = (bin, modules, owner) => {
  if (!modules) return []
  const dir = bin_dir(bin)
  const target = dir + '/modules'
  return [
    'rm -rf ' + shq(target + '.new'),
    'mkdir -p ' + shq(target + '.new'),
    'tar -xzf ' + shq(modules) + ' -C ' + shq(target + '.new'),
    'rm -f ' + shq(modules),
    'rm -rf ' + shq(target),
    'mv ' + shq(target + '.new') + ' ' + shq(target),
    ...(owner ? ['chown -R ' + shq(owner) + ' ' + shq(target)] : []),
  ]
}

const bin_dir = (bin) => {
  const slash = bin.lastIndexOf('/')
  return slash <= 0 ? '/' : bin.slice(0, slash)
}

const runtime_env = (uid) => (uid === null ? [] : ['export XDG_RUNTIME_DIR=' + shq('/run/user/' + uid)])

const owner_line = (owner, path) => (owner ? ['chown ' + shq(owner) + ' ' + shq(path)] : [])

const caps_line = (caps, bin) => {
  if (caps === 'file') return ['sudo -n setcap cap_net_bind_service=+ep ' + shq(bin)]
  if (caps === 'bless') return [shq(bin) + ' dev bless --bin ' + shq(bin)]
  return []
}

const as_error = (message) => new Error(message)

const failed = (error) => ({ status: 'failed', error: error instanceof Error ? error.message : String(error) })
