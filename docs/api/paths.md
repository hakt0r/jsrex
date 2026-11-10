# `paths.js` — config and state roots

```js
import { configDir, configFile, stateDir } from 'rt:std'
```

`paths.js` is an internal module, not an `rt:` specifier. Those three functions
are re-exported by `rt:std`; `stateChild` is internal to the runtime's own
modules.

Resolves the two roots once per call. An explicit environment variable wins over
XDG, which wins over the home directory, which wins over the system default.

| Function | Resolution (highest first) |
| --- | --- |
| `configDir()` | `JSREX_CONFIG_DIR` → `$XDG_CONFIG_HOME/jsrex` → `~/.config/jsrex` → `/etc/jsrex` |
| `stateDir()` | `JSREX_STATE_DIR` → `$XDG_STATE_HOME/jsrex` → `~/.local/state/jsrex` → `/var/lib/jsrex` |
| `configFile()` | `<configDir>/config.json` |
| `stateChild(name)` | `<stateDir>/<name>` |

`$HOME` is only used for a non-root user. A system service (no `HOME`, or root)
lands on `/etc/jsrex` and `/var/lib/jsrex`.

## Example

```js
import { stateDir } from 'rt:std'

const cells = `${stateDir()}/cells`
const log = `${stateDir()}/logs/app.log`
```

## Injectable lookup

Each function takes an optional `lookup` function, which makes the resolution
testable without touching the process environment:

```js
const fake = (key) => ({ HOME: '/home/test', JSREX_CONFIG_DIR: '/srv/cfg' })[key]
configDir(fake)   // '/srv/cfg'
```

## Notes

- These are pure path computations; they do not create directories.
- There is no `<config>/env` file and no env-file loader. Move settings into
  `config.json` instead; see [the configuration guide](../guides/config.md).
