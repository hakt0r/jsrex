import { env } from './io.js'
import { normalize, render_unit } from './service/unit.js'
import {
  install,
  installed,
  log_stream,
  notify_ready,
  status_service,
  uninstall,
  unit_path,
  verb,
} from './service/scope.js'

const print = (text) => console.log(text)

export const service = (spec, deps = {}) => {
  const unit = normalize(spec)
  return {
    spec: unit,
    unit: () => render_unit(unit),
    path: () => unit_path(unit.name, unit.scope, deps.io ?? { env }),
    install: (options) => install(unit, render_unit(unit), deps, options),
    uninstall: () => uninstall(unit, deps),
    installed: () => installed(unit, deps),
    enable: () => verb(unit, 'enable', deps),
    disable: () => verb(unit, 'disable', deps),
    start: () => verb(unit, 'start', deps),
    stop: () => verb(unit, 'stop', deps),
    restart: () => verb(unit, 'restart', deps),
    status: () => status_service(unit, deps),
    log: () => log_stream(unit, deps),
    ready: () => notify_ready(deps),
  }
}

const VERBS = {
  install: (svc, options) => svc.install(options),
  uninstall: (svc) => svc.uninstall(),
  enable: (svc) => svc.enable(),
  disable: (svc) => svc.disable(),
  start: (svc) => svc.start(),
  stop: (svc) => svc.stop(),
  restart: (svc) => svc.restart(),
  status: (svc) => svc.status(),
  log: (svc) => svc.log(),
  ready: (svc) => svc.ready(),
  unit: (svc) => print(svc.unit()),
}

const parse = (argv) => {
  const options = { start: false, enable: true, scope: null, json: false }
  const names = []
  for (const arg of argv) {
    if (arg === '--start' || arg === '--now') options.start = true
    else if (arg === '--no-enable') options.enable = false
    else if (arg === '--json') options.json = true
    else if (arg.startsWith('--scope=')) options.scope = arg.slice('--scope='.length)
    else if (!arg.startsWith('-')) names.push(arg)
  }
  return { options, names }
}

const select = (services, names, scope) =>
  Object.entries(services)
    .filter(([name]) => names.length === 0 || names.includes(name))
    .filter(([, svc]) => scope == null || svc.spec.scope === scope)

const list = async (services) => {
  for (const [name, svc] of Object.entries(services)) {
    const found = typeof svc.installed === 'function' ? await svc.installed() : false
    print(`${found ? 'installed' : 'missing  '}  ${name}  ${svc.path()}`)
  }
}

export const run_cli = async (services, argv = []) => {
  const [verb, ...rest] = argv
  if (!verb || verb === 'list') return list(services)
  const action = VERBS[verb]
  if (!action) {
    const known = [...Object.keys(VERBS), 'list'].join(', ')
    throw new Error(`rt:service: unknown verb ${JSON.stringify(verb)} (${known})`)
  }
  const { options, names } = parse(rest)
  const selected = select(services, names, options.scope)
  if (selected.length === 0) throw new Error(`rt:service: no service matched ${JSON.stringify(names)}`)
  for (const [name, svc] of selected) {
    const result = await action(svc, options)
    if (verb === 'status' && result?.stdout) print(result.stdout)
    if (verb === 'install') print(`${name}: ${result}`)
  }
}

export { escape_unit_name, exec_line } from './service/unit.js'
export { bless, blessed, unbless } from './service/caps.js'
