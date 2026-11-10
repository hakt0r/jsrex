# `rt:service` — systemd units from JS

Describe a service once; render, install and control its systemd unit from
JavaScript. No template file and no copy-pasted `ExecStart=`.

```js
import { service, run_cli, escape_unit_name, exec_line } from 'rt:service'
```

## `service(spec)`

```js
import { service } from 'rt:service'

const app = service({
  name: 'myapp',
  description: 'my app',
  exec: ['/usr/local/bin/jsrex', 'run', '/srv/myapp/main.js'],
  workdir: '/srv/myapp',
  user: 'www-data',
  env: { APP_MODE: 'production' },
  scope: 'system',
  restart: 'always',
})

console.log(app.unit())        // the unit text
await app.install()
await app.enable()
await app.start()
```

### Spec

| Key | Default | Meaning |
| --- | --- | --- |
| `name` | required | Unit name (validated) |
| `scope` | `'user'` | `'user'` or `'system'` |
| `description` | `name` | `Description=` |
| `exec` | required | String or argv array |
| `type` | `'simple'` | systemd `Type=` |
| `restart` | `'on-failure'` | `Restart=` |
| `restartSec` | `6` | `RestartSec=` |
| `after`, `before`, `requires`, `wants` | sensible | Ordering/dependency |
| `wantedBy` | `'default.target'` | `[Install]` |
| `env` | `{}` | `Environment=` |
| `environmentFile` | `[]` | `EnvironmentFile=` |
| `workdir`, `user`, `group`, `umask` | — | Process settings |
| `capabilities` | `[]` | `AmbientCapabilities=` |
| `nice`, `limitNoFile`, `timeoutStopSec`, `killSignal` | — | Tuning |
| `standardOutput`, `standardError` | — | Logging |
| `notifyAccess` | `all` for `type: notify` | `NotifyAccess=` |
| `extra` | `{}` | Raw `Key=Value` passthrough |

### Handle

| Member | Meaning |
| --- | --- |
| `spec` | The normalized spec |
| `unit()` | The rendered unit file text |
| `path()` | Where the unit is installed |
| `install(options)` | Write the unit (`{ start, enable, scope }`) |
| `uninstall()` | Remove it |
| `installed()` | Boolean |
| `enable()`, `disable()`, `start()`, `stop()`, `restart()` | `systemctl` verbs |
| `status()` | `systemctl status` result |
| `log()` | A live log stream |
| `ready()` | `sd_notify` readiness (for `Type=notify`) |

## `run_cli(services, argv)`

A dispatcher for a script that manages several services.

```js
// bin/services.js
import { service, run_cli } from 'rt:service'

const services = {
  api: service({ name: 'myapp-api', exec: [...] }),
  worker: service({ name: 'myapp-worker', exec: [...] }),
}

await run_cli(services, args().slice(1))
```

```sh
jsrex run bin/services.js install api --start
jsrex run bin/services.js status
jsrex run bin/services.js restart --scope=system
```

Verbs: `install`, `uninstall`, `enable`, `disable`, `start`, `stop`, `restart`,
`status`, `log`, `ready`, `unit`, `list`. Flags: `--start`/`--now`,
`--no-enable`, `--json`, `--scope=<user|system>`.

## Helpers

- `escape_unit_name(name)` validates a unit name.
- `exec_line(exec)` quotes an argv array for `ExecStart=`.
- `bless({ binary })` / `unbless({ binary })` / `blessed({ binary })` add or
  remove `cap_net_bind_service` (via `jsrex-bless` or `setcap`), so a service
  can bind port 443 without running as root.

## Notes

- The rendered unit is deterministic; diff it in code review instead of
  hand-editing `/etc/systemd/system`.
- `scope: 'system'` needs privilege. A user service lives under the user's
  systemd instance.
- See [Services](../guides/service.md) for the full unit reference.
