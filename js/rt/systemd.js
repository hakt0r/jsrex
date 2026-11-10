// rt:systemd — systemd and logind over the system bus (contracts.md §2).
//
//   import { available, notify, status, startUnit, units, unitProperty } from 'rt:systemd'
//   import { sessions, can, power } from 'rt:systemd'
//
//   if (available()) notify({ ready: true, status: 'serving' })
//   const { state, jobs } = status()
//   const job = await startUnit('cups.service')
//   const { units } = units()
//   const active = unitProperty('cups.service', 'ActiveState')
//   const { sessions } = sessions()
//   if (can('poweroff') === 'yes') power('poweroff', false)
//
// The native side is `rt-systemd` (`crates/rt-systemd`). Notify writes
// `$NOTIFY_SOCKET`, so the unit needs `Type=notify`; the other calls are
// one-shot method calls on the system bus.
//
// `notify` takes a record and builds the newline-separated `KEY=VALUE` payload:
// `ready`, `stopping` and `watchdog` become `READY=1`, `STOPPING=1` and
// `WATCHDOG=1`; `status` becomes `STATUS=…` and `mainPid` becomes
// `MAINPID=…`. Call it again on each watchdog interval to keep the service
// alive.
//
// `status()` is a cheap snapshot — a property read plus a job list — so a boot
// splash can poll it every frame without a spinner of its own. `state` is the
// systemd manager state (`running`, `degraded`, `maintenance`, …) and `jobs` is
// the queue at that instant.
//
// `units()` is the same kind of snapshot: `{ units: [{ name, description, load,
// active, sub, following, object }] }` from `ListUnits`. `unitProperty(unit,
// property)` reads one property off the `org.freedesktop.systemd1.Unit`
// interface and resolves to a plain value (`string`, `number`, `boolean`,
// array, object) or `null` when systemd does not have that property.
//
// `sessions()` lists logind's sessions as `{ sessions: [{ id, uid, user, seat,
// path }] }` and rejects with logind's error when it is not running. `can` and
// `power` take `'poweroff' | 'reboot' | 'suspend' | 'hibernate'`; `can` resolves
// to `'yes' | 'no' | 'na' | 'challenge'` and `power` asks logind to do it, with
// `interactive` (default `true`) allowing a polkit prompt.

const OP = Object.freeze({
  PROBE: 'op_systemd_probe',
  NOTIFY: 'op_systemd_notify',
  STATUS: 'op_systemd_status',
  START: 'op_systemd_unit_start',
  STOP: 'op_systemd_unit_stop',
  RESTART: 'op_systemd_unit_restart',
  UNITS: 'op_systemd_units',
  UNIT_PROPERTY: 'op_systemd_unit_property',
  SESSIONS: 'op_systemd_sessions',
  CAN: 'op_systemd_can',
  POWER: 'op_systemd_power',
})

const FLAGS = Object.freeze({
  ready: 'READY',
  stopping: 'STOPPING',
  watchdog: 'WATCHDOG',
})

const ACTIONS = Object.freeze({
  poweroff: 'PowerOff',
  reboot: 'Reboot',
  suspend: 'Suspend',
  hibernate: 'Hibernate',
})

const ACTIONS_HINT = 'poweroff, reboot, suspend or hibernate'

const call = (name, ...args) => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(`rt:systemd: "${name}" needs the jsrex runtime (core.op is unavailable)`)
  }
  return core.op(name, ...args)
}

const flag = (key, value) => (value ? `${FLAGS[key]}=1` : null)

const assignment = (key, value) => (value === undefined || value === null ? null : `${key}=${value}`)

const assignments = ({ ready, status, stopping, watchdog, mainPid }) =>
  [
    flag('ready', ready),
    assignment('STATUS', status),
    flag('stopping', stopping),
    flag('watchdog', watchdog),
    assignment('MAINPID', mainPid),
  ].filter(Boolean)

const payload = (state) => assignments(state).join('\n')

const action = (name) => {
  const member = ACTIONS[name]
  if (member) return member
  throw new Error(`rt:systemd: unknown power action "${name}" (want ${ACTIONS_HINT})`)
}

/** Whether a system bus looks reachable. */
export const available = () => call(OP.PROBE)

/** Send an `sd_notify` payload built from `state`. */
export const notify = (state) => call(OP.NOTIFY, payload(state))

/** Read the manager state and its current job list. Poll-friendly. */
export const status = () => call(OP.STATUS)

/** Start `unit`; resolves to the job object path. */
export const startUnit = (unit, mode = 'replace') => call(OP.START, unit, mode)

/** Stop `unit`; resolves to the job object path. */
export const stopUnit = (unit, mode = 'replace') => call(OP.STOP, unit, mode)

/** Restart `unit`; resolves to the job object path. */
export const restartUnit = (unit, mode = 'replace') => call(OP.RESTART, unit, mode)

/** Every unit the manager knows; poll-friendly. */
export const units = () => call(OP.UNITS)

/** One property of `unit`, or `null` when systemd does not have it. */
export const unitProperty = (unit, property) => call(OP.UNIT_PROPERTY, unit, property)

/** logind's sessions. Rejects when logind is not running. */
export const sessions = () => call(OP.SESSIONS)

/** `'yes' | 'no' | 'na' | 'challenge'` for `action`. */
export const can = (name) => call(OP.CAN, action(name))

/** Ask logind for `action`; `interactive` allows a polkit prompt. */
export const power = (name, interactive = true) => call(OP.POWER, action(name), interactive)
