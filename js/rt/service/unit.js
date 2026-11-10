const NAME = /^[A-Za-z0-9][A-Za-z0-9_.:@-]*$/
const SIMPLE = /^[A-Za-z0-9_./:@+=,-]+$/
const RESTART = new Set(['no', 'on-success', 'on-failure', 'on-abnormal', 'on-watchdog', 'on-abort', 'always'])
const TYPE = new Set(['simple', 'exec', 'forking', 'oneshot', 'notify', 'idle'])

const quote = (value) => {
  const text = String(value)
  if (SIMPLE.test(text) && !text.includes('$') && !text.includes('%')) return text
  const escaped = text.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\$/g, '$$$$').replace(/%/g, '%%')
  return `"${escaped}"`
}

const env_value = (value) => String(value).replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\n/g, ' ')

export const escape_unit_name = (name) => {
  if (typeof name !== 'string' || !NAME.test(name)) {
    throw new TypeError(`rt:service: invalid unit name ${JSON.stringify(name)}`)
  }
  return name
}

export const exec_line = (exec) => {
  const args = Array.isArray(exec) ? exec : [exec]
  if (args.length === 0) throw new TypeError('rt:service: exec must not be empty')
  return args.map(quote).join(' ')
}

export const assignment = (key, value) => `${key}=${value}`

const lines_of = (values) => (Array.isArray(values) ? values : [values]).filter(Boolean)

const append = (lines, prefix, values) => {
  const items = lines_of(values)
  if (items.length === 0) return
  lines.push(`${prefix}=${items.join(' ')}`)
}

export const normalize = (spec) => {
  if (!spec || typeof spec !== 'object') throw new TypeError('rt:service: a service spec is required')
  const name = escape_unit_name(spec.name)
  const scope = spec.scope ?? 'user'
  if (scope !== 'user' && scope !== 'system') throw new TypeError(`rt:service: unknown scope ${JSON.stringify(scope)}`)
  const type = spec.type ?? 'simple'
  if (!TYPE.has(type)) throw new TypeError(`rt:service: unknown Type=${type}`)
  const restart = spec.restart ?? 'on-failure'
  if (!RESTART.has(restart)) throw new TypeError(`rt:service: unknown Restart=${restart}`)
  return {
    name,
    scope,
    description: spec.description ?? name,
    exec: spec.exec,
    type,
    restart,
    restartSec: spec.restartSec ?? 6,
    restartPreventExitStatus: spec.restartPreventExitStatus ?? [],
    after: spec.after ?? ['network-online.target'],
    before: spec.before ?? [],
    requires: spec.requires ?? [],
    wants: spec.wants ?? [],
    wantedBy: spec.wantedBy ?? 'default.target',
    env: spec.env ?? {},
    environmentFile: spec.environmentFile ?? [],
    workdir: spec.workdir ?? null,
    user: spec.user ?? null,
    group: spec.group ?? null,
    umask: spec.umask ?? null,
    capabilities: spec.capabilities ?? [],
    nice: spec.nice ?? null,
    limitNoFile: spec.limitNoFile ?? null,
    timeoutStopSec: spec.timeoutStopSec ?? null,
    killSignal: spec.killSignal ?? null,
    standardOutput: spec.standardOutput ?? null,
    standardError: spec.standardError ?? null,
    notifyAccess: spec.notifyAccess ?? (type === 'notify' ? 'all' : null),
    extra: spec.extra ?? {},
  }
}

export const render_unit = (spec) => {
  const unit = normalize(spec)
  if (!unit.exec) throw new TypeError('rt:service: exec is required')
  const out = ['[Unit]', assignment('Description', unit.description)]
  append(out, 'After', unit.after)
  append(out, 'Before', unit.before)
  append(out, 'Requires', unit.requires)
  append(out, 'Wants', unit.wants)
  out.push('', '[Service]', assignment('Type', unit.type))
  if (unit.notifyAccess) out.push(assignment('NotifyAccess', unit.notifyAccess))
  if (unit.workdir) out.push(assignment('WorkingDirectory', unit.workdir))
  if (unit.user) out.push(assignment('User', unit.user))
  if (unit.group) out.push(assignment('Group', unit.group))
  if (unit.umask) out.push(assignment('UMask', unit.umask))
  if (unit.nice != null) out.push(assignment('Nice', unit.nice))
  if (unit.limitNoFile != null) out.push(assignment('LimitNOFILE', unit.limitNoFile))
  if (unit.timeoutStopSec != null) out.push(assignment('TimeoutStopSec', unit.timeoutStopSec))
  if (unit.killSignal) out.push(assignment('KillSignal', unit.killSignal))
  if (unit.standardOutput) out.push(assignment('StandardOutput', unit.standardOutput))
  if (unit.standardError) out.push(assignment('StandardError', unit.standardError))
  append(out, 'EnvironmentFile', unit.environmentFile)
  for (const [key, value] of Object.entries(unit.env)) {
    out.push(`Environment="${env_value(key)}=${env_value(value)}"`)
  }
  append(out, 'AmbientCapabilities', unit.capabilities)
  for (const [key, value] of Object.entries(unit.extra)) out.push(assignment(key, value))
  out.push(assignment('ExecStart', exec_line(unit.exec)))
  out.push(assignment('Restart', unit.restart), assignment('RestartSec', `${unit.restartSec}s`))
  if (unit.restartPreventExitStatus.length > 0) {
    out.push(assignment('RestartPreventExitStatus', unit.restartPreventExitStatus.join(' ')))
  }
  out.push('', '[Install]', assignment('WantedBy', unit.wantedBy), '')
  return out.join('\n')
}
