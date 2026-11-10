import { env, readFile } from '../io.js'
import { fetch } from '../http.js'
import { Command } from '../process.js'
import { create_config } from './config.js'
import { build_artifacts } from './engine-build.js'
import { check_health } from './engine-health.js'
import { install_target } from './engine-install.js'
import { cloud_root, plan_target, select_nodes } from './engine-plan.js'

const DEFAULT_CLOUD_ROOT = '/_cloud'
const MINT_HINT = ' --preset cloud'

const the_error = (error) => error
const as_empty = () => ''
const TEXT = { encoding: 'utf-8' }
const truthy = (value) => value === true || value === 'true'
const pad = (value, width) => String(value).padEnd(width)

export const run_engine = async (options) => {
  const config = create_config()
  const loaded = await config.load()
  if (!loaded.ok) throw new Error('deploy engine: ' + loaded.error)
  const source = await cloud_source(options, config, loaded)
  const records = await fetch_graph(source)
  const selected = select_nodes(records, selection_of(options))
  const planned = await plan_all(selected, loaded)
  if (!truthy(options.json)) print_plan(planned)
  if (truthy(options.dryRun)) return dry_run(planned, options)
  const build = await build_artifacts(arches_of(planned), build_options(options))
  const results = await install_all(planned, build, options, { config, loaded }).finally(build.cleanup)
  report(planned, results, options)
  throw_if_failed(results)
}

const cloud_source = async (options, config, loaded) => {
  if (options.to) return direct_source(options)
  const name = options.from ?? loaded.project?.node ?? loaded.nodes?.default
  const resolved = config.resolve_node({ node: name }, loaded, 'cloud')
  if (!resolved.ok) throw new Error('deploy engine: ' + describe(resolved))
  const token = await config.resolve_token({ ...options, operation: 'cloud' }, loaded, { name: resolved.name })
  if (!token.ok) {
    const hint = ' (run jsrex token mint ' + resolved.name + MINT_HINT + ')'
    throw new Error('deploy engine: ' + token.message + hint)
  }
  const url = options.graph ? String(options.graph).replace(/\/+$/, '') : resolved.url
  const root = options.root ?? (options.graph ? DEFAULT_CLOUD_ROOT : resolved.root)
  return { url, root, token: token.token }
}

const direct_source = async (options) => ({
  url: String(options.to).replace(/\/+$/, ''),
  root: options.root ?? DEFAULT_CLOUD_ROOT,
  token: await explicit_token(options),
})

const explicit_token = async (options) => {
  if (options.token) return options.token
  if (options.tokenFile) return (await readFile(options.tokenFile, { encoding: 'utf8' })).trim()
  if (options.tokenEnv) return require_value(env(options.tokenEnv), 'env ' + options.tokenEnv)
  throw new Error('deploy engine: --token, --token-file or --token-env is required with --to')
}

const require_value = (value, name) => {
  if (typeof value !== 'string' || value === '') throw new Error('deploy engine: ' + name + ' is empty')
  return value
}

const fetch_graph = async (source) => {
  const url = source.url + cloud_root(source.root) + '/graph'
  const response = await fetch(url, { headers: auth_headers(source.token) })
  if (!response.ok) {
    const detail = await response.text().catch(as_empty)
    throw new Error('deploy engine: graph ' + response.status + ' ' + detail)
  }
  const body = await response.json().catch(the_error)
  if (body instanceof Error) throw new Error('deploy engine: graph response is not JSON')
  return Array.isArray(body.records) ? body.records : []
}

const auth_headers = (token) => ({ authorization: 'Bearer ' + token })

const selection_of = (options) => ({
  all: truthy(options.all),
  tag: options.tag ?? null,
  node: options.node ?? null,
})

const plan_all = async (records, loaded) => {
  const planned = []
  for (const record of records) {
    const local = loaded.nodes?.nodes?.[record.name] ?? null
    const entry = plan_target(record, local)
    if (!entry.ok) {
      planned.push({ name: record.name, error: entry.error })
      continue
    }
    const arch = entry.target.arch ?? (await detect_arch(entry.target.ssh).catch(the_error))
    if (arch instanceof Error || typeof arch !== 'string' || arch === '') {
      planned.push({ name: record.name, error: error_message(arch, 'cannot detect arch for ' + record.name) })
      continue
    }
    entry.target.arch = arch
    entry.target.runtime.arch = arch
    planned.push({ name: record.name, target: entry.target })
  }
  return planned
}

const detect_arch = async (ssh) => {
  const result = await new Command('ssh', { args: ['-o', 'BatchMode=yes', ssh, 'uname', '-m'], stdout: TEXT, stderr: TEXT }).output().catch(the_error)
  if (result instanceof Error || !result.success) throw new Error('ssh uname -m failed for ' + ssh)
  return result.stdout.trim()
}

const error_message = (error, fallback) => (error instanceof Error ? error.message : fallback)

const arches_of = (planned) => [...new Set(planned.filter((entry) => entry.target).map((entry) => entry.target.arch))]

const build_options = (options) => ({ ref: options.ref ?? 'HEAD', cwd: env('PWD') ?? '.' })

const dry_run = (planned, options) => {
  const results = planned.filter((entry) => !entry.target).map(failure_result)
  report(planned, results, options)
  throw_if_failed(results)
}

const install_all = async (planned, build, options, deps) => {
  const results = []
  for (const entry of planned) {
    if (!entry.target) {
      results.push(failure_result(entry))
      continue
    }
    results.push(await install_one(entry.target, build, options, deps))
  }
  return results
}

const install_one = async (target, build, options, deps) => {
  const artifact = build.artifacts[target.arch]
  if (!artifact) return failure_result({ name: target.name, error: 'no artifact for ' + target.arch })
  const installed = await install_target(target, artifact, { force: options.force, shortref: build.shortref })
  const result = result_of(target, installed)
  if (truthy(options.health) && installed.status !== 'failed') await add_health(result, target, { ...deps, options })
  return result
}

const add_health = async (result, target, deps) => {
  const health = await check_health(target, deps)
  result.health = health.status
  if (health.error) result.healthError = health.error
}

const result_of = (target, installed) => ({
  name: target.name,
  arch: target.arch,
  status: installed.status,
  ...(installed.error ? { error: installed.error } : {}),
})

const failure_result = (entry) => ({ name: entry.name, arch: null, status: 'failed', error: entry.error })

const print_plan = (planned) => {
  console.log('')
  console.log(pad('NODE', 12) + ' ' + pad('ARCH', 10) + ' ' + pad('UNIT', 24) + ' BIN')
  for (const entry of planned) {
    if (!entry.target) {
      console.log(pad(entry.name, 12) + ' ' + pad('-', 10) + ' ' + pad('-', 24) + ' ' + entry.error)
      continue
    }
    const target = entry.target
    const line = [pad(target.name, 12), pad(target.arch, 10), pad(target.runtime.unit, 24), target.runtime.bin]
    console.log(line.join(' '))
  }
}

const report = (planned, results, options) => {
  if (truthy(options.json)) return print_json(planned, results)
  print_results(results)
}

const print_json = (planned, results) => {
  console.log(JSON.stringify({ plan: planned.map(plan_row), results }, null, 2))
}

const plan_row = (entry) => {
  if (!entry.target) return { name: entry.name, error: entry.error }
  const target = entry.target
  return {
    name: target.name,
    arch: target.arch,
    unit: target.runtime.unit,
    bin: target.runtime.bin,
    scope: target.runtime.scope,
    owner: target.runtime.owner,
    caps: target.runtime.caps,
    url: target.url,
    ssh: target.ssh,
  }
}

const print_results = (results) => {
  for (const result of results) {
    if (result.status === 'failed') {
      console.error(pad(result.name, 12) + ' failed: ' + (result.error ?? 'unknown error'))
      continue
    }
    console.log(pad(result.name, 12) + ' ' + result.status)
    if (result.health === 'healthy') console.log(pad(result.name, 12) + ' healthy')
    else if (result.health) print_health(result)
  }
}

const print_health = (result) => {
  console.log(pad(result.name, 12) + ' health ' + result.health + ': ' + (result.healthError ?? ''))
}

const throw_if_failed = (results) => {
  const failures = results.filter((result) => result.status === 'failed')
  if (failures.length > 0) throw new Error('deploy engine: ' + failures.length + ' node(s) failed')
}

const describe = (resolved) =>
  Array.isArray(resolved.nodes) && resolved.nodes.length > 0
    ? resolved.message + ': ' + resolved.nodes.join(', ')
    : resolved.message
