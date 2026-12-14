# `rt:systemd` — systemd and logind over the system bus

Eleven thin calls over systemd and logind. The native side is `rt-systemd`
(`crates/rt-systemd`), which speaks the system bus without linking `libsystemd`.

```js
import {
  available, notify, status, startUnit, stopUnit, restartUnit,
  units, unitProperty, sessions, can, power,
} from 'rt:systemd'

if (available()) notify({ ready: true, status: 'serving' })

const { state, jobs } = status()
const job = await startUnit('cups.service')
const { units: all } = units()
const active = await unitProperty('cups.service', 'ActiveState')
const { sessions: logins } = await sessions()
if (await can('poweroff') === 'yes') await power('poweroff', false)
```

## `available()`

Whether a system bus looks reachable (`op_systemd_probe`): either
`$DBUS_SYSTEM_BUS_ADDRESS` is set or `/run/dbus/system_bus_socket` exists.

## `notify(state)`

Send an `sd_notify` datagram to `$NOTIFY_SOCKET`. The unit needs
`Type=notify`; call this again on each watchdog interval to keep the service
alive. The payload is built as newline-separated assignments:

| State key | Wire line |
| --- | --- |
| `ready` | `READY=1` |
| `status` | `STATUS=<value>` |
| `stopping` | `STOPPING=1` |
| `watchdog` | `WATCHDOG=1` |
| `mainPid` | `MAINPID=<value>` |

```js
notify({ ready: true, status: 'serving :8080' })
notify({ watchdog: true })
notify({ stopping: true })
```

Boolean flags are emitted only when truthy; `status` and `mainPid` only when
defined and not `null`. A service started without `$NOTIFY_SOCKET` rejects.

## `status()`

A cheap snapshot — a property read plus a job list — suitable for polling every
frame. Returns `{ state, jobs }`, where `state` is the manager state (`running`,
`degraded`, `maintenance`, …) and `jobs` is the current queue.

```js
const { state, jobs } = status()
```

## `startUnit(unit, mode = 'replace')`, `stopUnit(unit, mode = 'replace')`, `restartUnit(unit, mode = 'replace')`

Submit a start, stop or restart job. Resolves to the job object path. `mode` is
passed through to systemd (for example `'replace'`, `'fail'` or
`'replace-irreversibly'`).

```js
const job = await startUnit('cups.service', 'replace')
await stopUnit('cups.service')
await restartUnit('cups.service')
```

## `units()`

Snapshot from `ListUnits`:

```js
const { units } = units()
for (const u of units) console.log(u.name, u.active, u.sub)
```

Each entry is `{ name, description, load, active, sub, following, object }`.

## `unitProperty(unit, property)`

Read one property off the `org.freedesktop.systemd1.Unit` interface. Resolves to
a plain value (`string`, `number`, `boolean`, array or object), or `null` when
systemd does not have that property.

```js
const activeState = await unitProperty('cups.service', 'ActiveState')
const names = await unitProperty('cups.service', 'Names')
```

## `sessions()`

List logind's sessions as `{ sessions: [{ id, uid, user, seat, path }] }`.
Rejects with logind's error when logind is not running.

```js
const { sessions } = await sessions()
```

## `can(name)` and `power(name, interactive = true)`

Both accept one of `'poweroff'`, `'reboot'`, `'suspend'`, `'hibernate'`; the
JavaScript layer maps them to the D-Bus members `PowerOff`, `Reboot`, `Suspend`
and `Hibernate`. An unknown action throws before the op runs.

`can` asks whether the action is allowed and resolves to `'yes'`, `'no'`, `'na'`
or `'challenge'`. `power` asks logind to perform it; `interactive` defaults to
`true` and allows a polkit prompt.

```js
if (await can('reboot') !== 'no') await power('reboot', false)
```

## Notes

- These are one-shot calls; there is no subscription or signal stream.
- `notify` writes `$NOTIFY_SOCKET`; everything else is a system bus method call.
- A missing bus, unit or logind rejects or returns `null` for a missing property;
  without the runtime bridge calls throw a `needs the jsrex runtime` error.
- For describing and installing units from JS, see [`rt:service`](./service.md)
  and the [services guide](../guides/service.md).
