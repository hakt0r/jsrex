# `config.js` — structured configuration

```js
import { loadConfig, configValue, appSection } from 'rt:std'
```

`config.js` is an internal module, not an `rt:` specifier. `rt:std` re-exports
its public functions (`loadConfig`, `configValue`, `appSection`, `configDir`,
`configFile`, `stateDir`).

Configuration is a JSON file under the config root. A missing or malformed file
reads as `{}`, so a bad hand edit never stops a process from booting. The runtime
itself reads only `JSREX_CONFIG_DIR` and `JSREX_STATE_DIR`; see the
[configuration guide](../guides/config.md) for root resolution.

## `loadConfig()`

```js
const config = await loadConfig()
// {} when the file is missing or malformed
```

## `configValue(path, fallback)`

Walks a dotted path and returns `fallback` when the key is absent.

```js
const apps = await configValue(['apps'], '/var/lib/jsrex/apps')
const staging = await configValue(['acme', 'staging'], false)
```

## `appSection(name)`

Returns one app's object from the top level of the file.

```js
const dns = await appSection('dns')   // {} when absent
```

The per-app sections (`dns`, `auth`, `git`, `store`, `packages`, …) are described
in [app-config.md](../guides/app-config.md).

## `configDir`, `configFile`, `stateDir`

Re-exported from [`paths.js`](./paths.md).

```js
configDir()    // /etc/jsrex, $XDG_CONFIG_HOME/jsrex, or ~/.config/jsrex
configFile()   // <configDir>/config.json
stateDir()     // /var/lib/jsrex, $XDG_STATE_HOME/jsrex, or ~/.local/state/jsrex
```

## Example

```js
import { loadConfig, configValue } from 'rt:std'
import { serve } from 'rt:std'

const port = await configValue(['http', 'port'], 3000)
const config = await loadConfig()

serve({ port }, () => new Response(JSON.stringify(config)))
```

## Notes

- Applications should read their own options from this file, not from ad-hoc
  environment variables. `loadConfig` and `configValue` are the one supported
  path.
- The file is read on every call; cache the result yourself if you read it on a
  hot path.
