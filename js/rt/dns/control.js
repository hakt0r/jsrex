import { Command, appSection } from 'rt:std'

const CONFIG = await appSection('dns')
const CONTROL = CONFIG.control ?? {}

const DEFAULT_BIN = 'dnsrex'
const DEFAULT_SERVER = '127.0.0.1:8053'
const DEFAULT_TOKEN = '/etc/dnsrex/control.token'
const DEFAULT_TIMEOUT = 5000

const the_error = (error) => error
const as_empty = () => ''
const as_null = () => null

const parse = (text) =>
  Promise.resolve()
    .then(() => JSON.parse(text))
    .then((value) => (value && typeof value === 'object' ? value : null))
    .catch(as_null)

const positive = (value, fallback) => {
  const number = Number(value)
  return Number.isFinite(number) && number > 0 ? number : fallback
}

const resolve = (options) => {
  const control = options.config ?? CONTROL
  return {
    bin: options.bin ?? control.bin ?? DEFAULT_BIN,
    server: options.server ?? control.server ?? DEFAULT_SERVER,
    tokenFile: options.tokenFile ?? control.tokenFile ?? DEFAULT_TOKEN,
    timeout: positive(options.timeout ?? control.timeout, DEFAULT_TIMEOUT),
    env: options.env ?? {},
  }
}

const serverOf = (where) => (typeof where === 'string' ? where : where?.server)

const endpoint = (settings, server) => [
  '--server',
  server ?? settings.server,
  '--token-file',
  settings.tokenFile,
]

const spawn = (settings, args, stdin) => {
  const options = {
    stdin: stdin == null ? 'null' : 'piped',
    stdout: 'piped',
    stderr: 'piped',
    signal: AbortSignal.timeout(settings.timeout),
    args,
  }
  if (Object.keys(settings.env).length > 0) options.env = settings.env
  return Promise.resolve()
    .then(() => new Command(settings.bin, options).spawn())
    .catch(the_error)
}

const run = async (settings, args, stdin = null) => {
  const child = await spawn(settings, [...args, '--json'], stdin)
  if (child instanceof Error) return { ok: false, code: 'control', message: child.message }
  if (stdin != null) await child.stdin.end(stdin).catch(the_error)
  const [out, err, status] = await Promise.all([
    child.stdout.text().catch(as_empty),
    child.stderr.text().catch(as_empty),
    child.status.catch(the_error),
  ])
  const value = await parse(out)
  if (value !== null) return value
  return {
    ok: false,
    code: 'control',
    message: err.trim() || `dnsrex exited ${status?.code ?? 'unknown'} without JSON`,
  }
}

export const createControl = (options = {}) => {
  const settings = resolve(options)
  return {
    status: (where) => run(settings, ['status', ...endpoint(settings, serverOf(where))]),
    zone: (where) => run(settings, ['zone', ...endpoint(settings, serverOf(where))]),
    publish: (text, flags = {}) =>
      run(
        settings,
        ['publish', ...endpoint(settings, serverOf(flags)), '--data', '-', '--if-seq', String(flags.ifSeq ?? 0)],
        text,
      ),
    check: (text) => run(settings, ['check', '--data', '-'], text),
  }
}
