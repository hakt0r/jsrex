import { Command } from '../process.js'
import { chmod, stat } from '../io.js'

const BIND = 'cap_net_bind_service'
const HELPER = '/usr/local/libexec/jsrex-bless'
const THE_ERROR = (error) => error
const MISSING = () => false
const GETCAP = ['/usr/sbin/getcap', '/sbin/getcap', '/usr/bin/getcap', '/bin/getcap']

const wait_for = (argv) => {
  const child = new Command(argv[0], {
    args: argv.slice(1),
    stdin: 'inherit',
    stdout: 'inherit',
    stderr: 'inherit',
  }).spawn()
  return child.status
}

const status_of = (argv, deps) => (deps.run ?? wait_for)(argv)

const output_of = (argv, deps) =>
  (deps.output ??
    ((args) =>
      new Command(args[0], {
        args: args.slice(1),
        stdout: { encoding: 'utf8' },
        stderr: { encoding: 'utf8' },
      }).output()))(argv)

const exists = (path) => stat(path).then(() => true, MISSING)

const getcap_bin = async (deps) => {
  if (typeof deps.getcap === 'string') return deps.getcap
  for (const path of GETCAP) if (await exists(path)) return path
  return 'getcap'
}

const realpath = async (binary, deps) => {
  if (typeof deps.realpath === 'function') return deps.realpath(binary)
  const result = await output_of(['readlink', '-f', binary], deps).catch(THE_ERROR)
  if (result instanceof Error || result.success === false) return binary
  return String(result.stdout ?? '').trim() || binary
}

const target = async (options, deps) => {
  const binary = options.binary
  if (typeof binary !== 'string' || binary === '') throw new TypeError('rt:service: a binary path is required')
  return realpath(binary, deps)
}

const helper_of = async (deps) => {
  if (deps.helper === null) return null
  if (typeof deps.helper === 'string') return deps.helper
  return (await exists(HELPER)) ? HELPER : null
}

export const capability = (options = {}) => options.capability ?? BIND

export const bless = async (options = {}, deps = {}) => {
  const binary = await target(options, deps)
  const cap = capability(options)
  const helper = cap === BIND ? await helper_of(deps) : null
  if (helper !== null) {
    await chmod(binary, 0o755).catch(THE_ERROR)
    const result = await status_of([helper, 'add', binary], deps)
    if (!result.success) throw new Error(`rt:service: ${helper} failed for ${binary}`)
    return { binary, capability: cap, blessed: true, helper }
  }
  const result = await status_of(['sudo', 'setcap', `${cap}=+ep`, binary], deps)
  if (!result.success) throw new Error(`rt:service: setcap failed for ${binary}`)
  return { binary, capability: cap, blessed: true }
}

export const unbless = async (options = {}, deps = {}) => {
  const binary = await target(options, deps)
  const helper = await helper_of(deps)
  if (helper !== null) {
    const result = await status_of([helper, 'remove', binary], deps)
    if (!result.success) throw new Error(`rt:service: ${helper} failed for ${binary}`)
    return { binary, blessed: false, helper }
  }
  const result = await status_of(['sudo', 'setcap', '-r', binary], deps)
  if (!result.success) throw new Error(`rt:service: setcap -r failed for ${binary}`)
  return { binary, blessed: false }
}

export const blessed = async (options = {}, deps = {}) => {
  const binary = await target(options, deps)
  const result = await output_of([await getcap_bin(deps), binary], deps).catch(THE_ERROR)
  if (result instanceof Error) return false
  return String(result.stdout ?? '').includes(capability(options))
}
