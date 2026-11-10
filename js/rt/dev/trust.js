import { env, stat } from '../io.js'
import { Command } from '../process.js'
import { defaultTlsDir } from './paths.js'

const LABEL = 'jsrex development CA'
const MKCERT = 'mkcert'
const CERTUTIL = 'certutil'
const TIMEOUT = 15_000

const the_error = (error) => error
const as_empty = () => ''
const as_false = () => false
const noop = () => {}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const exists = (path) => stat(path).then((info) => info.is_dir === true || info.is_file === true).catch(as_false)

const output = (bin, args, env) =>
  new Command(bin, {
    args,
    env,
    stdout: { encoding: 'utf-8' },
    stderr: { encoding: 'utf-8' },
  }).output().catch(the_error)

const bounded = async (bin, args, env) => {
  const child = new Command(bin, {
    args,
    env,
    stdin: 'null',
    stdout: 'piped',
    stderr: 'piped',
  }).spawn()
  const timed_out = sleep(TIMEOUT).then(() => {
    child.kill('SIGTERM').catch(noop)
    return { success: false, code: null, timedOut: true }
  })
  const status = await Promise.race([child.status, timed_out])
  const stderr = child.stderr === null ? '' : await child.stderr.text().catch(as_empty)
  return { ...status, stderr }
}

const nss_dbs = async (home) => {
  const candidates = [`${home}/.pki/nssdb`, `${home}/snap/chromium/current/.pki/nssdb`]
  const found = []
  for (const path of candidates) if (await exists(path)) found.push(path)
  return found
}

const certutil = (db, args) => output(CERTUTIL, ['-d', `sql:${db}`, ...args])

const install_nss = async (db, caPath) => {
  await certutil(db, ['-D', '-n', LABEL]).catch(noop)
  const added = await certutil(db, ['-A', '-t', 'C,,', '-n', LABEL, '-i', caPath])
  return added instanceof Error ? { ok: false, error: added.message } : { ok: added.success, error: added.stderr }
}

const remove_nss = async (db) => {
  const removed = await certutil(db, ['-D', '-n', LABEL])
  return removed instanceof Error
    ? { ok: false, error: removed.message }
    : { ok: removed.success, error: removed.stderr }
}

const user_trust = async (dir, home) => {
  const caPath = `${dir}/rootCA.pem`
  if (!(await exists(caPath))) return { ok: false, caPath, error: `missing ${caPath}` }
  const dbs = await nss_dbs(home)
  if (dbs.length === 0) return { ok: false, caPath, error: 'no NSS database found (install certutil/nss)' }
  const results = []
  for (const db of dbs) results.push({ db, ...(await install_nss(db, caPath)) })
  return { ok: results.every((result) => result.ok), caPath, method: 'nss', dbs: results }
}

const user_untrust = async (home) => {
  const dbs = await nss_dbs(home)
  const results = []
  for (const db of dbs) results.push({ db, ...(await remove_nss(db)) })
  return { ok: results.every((result) => result.ok), method: 'nss', dbs: results }
}

const mkcert = async (dir, args) => {
  const result = await bounded(MKCERT, args, { CAROOT: dir })
  return { ...result, method: 'mkcert', caPath: `${dir}/rootCA.pem` }
}

export async function trustLocalCa(options = {}) {
  const dir = options.dir ?? defaultTlsDir()
  const home = options.home ?? env('HOME') ?? '.'
  const scope = options.scope ?? 'user'
  if (scope === 'system') return mkcert(dir, ['-install'])
  const user = await user_trust(dir, home)
  if (user.ok || scope === 'user') return user
  const system = await mkcert(dir, ['-install'])
  return system.ok ? system : { ...system, error: system.error ?? user.error }
}

export async function untrustLocalCa(options = {}) {
  const dir = options.dir ?? defaultTlsDir()
  const home = options.home ?? env('HOME') ?? '.'
  const scope = options.scope ?? 'user'
  if (scope === 'system') return mkcert(dir, ['-uninstall'])
  const user = await user_untrust(home)
  if (user.ok || scope === 'user') return user
  return mkcert(dir, ['-uninstall'])
}
