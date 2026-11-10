# Services (`rt:service`)

One canonical way to describe, install and drive a systemd unit from a jsrex
app. FEMTA's `systemd_user()` was the shape; this is the runtime port, with both
scopes and no hidden shell strings.

## Spec

```js
import { service } from 'rt:service'

export const agent = service({
  name: 'rex-lama-agent',
  description: 'llama.cpp agent server on :8090',
  exec: ['/path/to/llama-server', '--port', '8090'],
  env: { HIP_VISIBLE_DEVICES: '0' },
  workdir: '/srv/app',
  type: 'simple',
  restart: 'on-failure',
  restartSec: 6,
  restartPreventExitStatus: [11, 130, 143],
  after: ['network-online.target'],
  requires: ['rex-lama-unsloth.service'],
  wantedBy: 'default.target',
})
```

`scope: 'user'` (default) writes `~/.config/systemd/user/<name>.service`;
`scope: 'system'` writes `/etc/systemd/system/<name>.service` through `sudo` and
adds `User`/`Group`/`AmbientCapabilities` when supplied. `type: 'notify'` adds
`NotifyAccess=all`.

Names must match `[A-Za-z0-9][A-Za-z0-9_.:@-]*`; a bad name is an error, not a
silently escaped path.

## Methods

```js
svc.unit()          // the rendered unit text
svc.path()          // where it is (or would be) installed
svc.install({ start, enable })
svc.uninstall()
svc.installed()
svc.enable() / disable() / start() / stop() / restart()
svc.status() / log()
svc.ready()         // systemd-notify --ready for Type=notify units
```

`install()` writes the unit, runs `daemon-reload`, then `enable`. It starts the
service only when you ask (`install({ start: true })`). That default exists so a
unit that loads a 27B model never starts because someone ran `install`.

## CLI

`run_cli()` turns a named registry into a small command surface, used by the
project's `cli.js`:

```js
import { args } from 'rt:os'
import { run_cli } from 'rt:service'
import { services } from './index.js'

await run_cli(services, args().slice(1))
```

```sh
jsrex run apps/lama/cli.js list
jsrex run apps/lama/cli.js unit rex-lama-agent
jsrex run apps/lama/cli.js install rex-lama-agent --no-enable
jsrex run apps/lama/cli.js status rex-lama-agent
```

Verbs: `list`, `unit`, `install`, `uninstall`, `enable`, `disable`, `start`,
`stop`, `restart`, `status`, `log`, `ready`. `install` understands `--start`,
`--no-enable` and `--scope=user|system`; every verb that takes names applies to
all services when none are given.

## Blessing the binary

A user unit cannot gain `AmbientCapabilities` on a normal desktop. The FEMTA
answer was to put the capability on the executable once. Rebuilding the binary
drops it, so there is a one-time privileged installer and then no more sudo:

```sh
jsrex task install-bless           # once, as your user; asks sudo only to install
jsrex dev bless --bin target/release/jsrex
jsrex dev caps                     # getcap check
jsrex dev unbless --bin target/release/jsrex
```

`bless` sets the target to `0755` before calling the helper (cargo honours the
caller's umask, often `0775`; the helper refuses a group-writable file).

`bless` defaults to `cap_net_bind_service` on the binary named by `config.json`
`bin` (`/usr/local/bin/jsrex`); pass `--bin` for another binary.

When the helper is installed, `jsrex dev bless` invokes it instead of `sudo`.
The helper is deliberately narrow: it only sets/removes
`cap_net_bind_service`, refuses symlinks, group/world-writable files, and files
not owned by the caller, and requires the basename `jsrex`. Anything else —
including `--capability` other than the bind capability — still goes through
`sudo setcap`. Without the helper, `bless` falls back to `sudo setcap`.

This is a development convenience: it makes `80/443` reachable from a user
service without a root unit.

## Escaping

`ExecStart` arguments are escaped for systemd (`%` → `%%`, `$` → `$$`, quotes and
backslashes inside double quotes). `Environment=` values are double-quoted with
`\` and `"` escaped. The tests in `js/test/service.smoke.js` pin both rules.
