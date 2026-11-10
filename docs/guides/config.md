# Configuration

jsrex resolves its two roots from two environment variables. Everything else is
a file under one of those roots, or a default; a surface may read its own
explicit overrides (`JSREX_BUS` for the bus name, `JSREX_STORE_*` for
`jsrex store`), documented with that surface.

## The two roots

`rt-paths` resolves both roots once per process. Each variable wins over the
defaults that follow it:

| root | variable | resolution (highest first) |
| --- | --- | --- |
| config | `JSREX_CONFIG_DIR` | `$JSREX_CONFIG_DIR` → `$XDG_CONFIG_HOME/jsrex` → `$HOME/.config/jsrex` (non-root user) → `/etc/jsrex` |
| state | `JSREX_STATE_DIR` | `$JSREX_STATE_DIR` → `$XDG_STATE_HOME/jsrex` → `$HOME/.local/state/jsrex` → `/var/lib/jsrex` |

`$HOME` is only used for a non-root user. A system service (no `HOME`, or root)
lands on `/etc/jsrex` and `/var/lib/jsrex`.

Nothing else is read from the process environment. There is no `<config>/env`
file and no env-file loader.

## `config.json`

`<config>/config.json` is structured JSON. Every key is optional. A missing or
malformed file is treated as empty, so a bad hand edit does not stop a process
from booting and every reader keeps its default.

```json
{
  "runtime": { "root": "/path/to/jsrex-checkout" },
  "engine": { "v8Flags": ["--flag", "--other"], "attachable": true },
  "tls": { "ktls": "eager", "ktlsRx": "multishot", "ticketKey": "<64 hex chars>" },
  "storage": "/path/to/storage",
  "apps": "/var/lib/jsrex/apps",
  "bin": "/usr/local/bin/jsrex",
  "acme": { "production": true, "allowMismatch": false, "force": false }
}
```

| key | default | meaning |
| --- | --- | --- |
| `runtime.root` | unset | run against a checkout instead of the tree embedded in the binary |
| `engine.v8Flags` | none | extra V8 flags, applied before V8 starts |
| `engine.attachable` | `false` | create the V8 inspector on the live isolate at startup |
| `tls.ktls` | adaptive | `off` pins rustls, `eager` installs at handshake |
| `tls.ktlsRx` | adaptive | `multishot` or `oneshot` receive policy |
| `tls.ticketKey` | generated | 64 hex characters (32 bytes) shared across workers |
| `storage` | `<state>/storage` | object storage root |
| `apps` | `/var/lib/jsrex/apps` | bundle root used by the cells console |
| `bin` | `/usr/local/bin/jsrex` | binary path used by `jsrex dev bless` |
| `acme.production` | `true` | `false` uses the staging directory |
| `acme.allowMismatch` | `false` | skip the A/AAAA guard before a DNS-01 order |
| `acme.force` | `false` | reorder even when the installed identities are fresh |

`tls.ktls` and `tls.ktlsRx` are omitted by default so the runtime keeps its
adaptive policy. `acme.production` is read by the cert service; it replaces the
old staging environment variable.

kTLS is installed without dropping a connection. The switch cancels the
multishot receive and installs the kernel record layer only once rustls has no
buffered plaintext, ciphertext or writes left; if a partial record still needs
bytes from the socket, the connection leaves the arming phase, re-arms its read
and retries on the next pump. A rejected record is not fed back to rustls: only
the queued fatal alert is flushed. See
[ADR-0016](../internals/decisions.md#adr-0016-ktls-is-installed-adaptively-whole-request-bodies-cross-as-arena-views).

A node entry can also carry its own identity for the entry module to read:
`node.host`, `node.email`, `node.name`, `node.acme.*`, `node.dns.*` and
`node.dyndns.*`. The runtime does not interpret these; the node's dyndns task reads
them and is the worked example. See [node-setup.md](../deploy/node-setup.md).

## Examples

### A user checkout

Point the config root at a project-local directory:

```sh
JSREX_CONFIG_DIR=~/src/jsrex/.config jsrex run apps/cv/index.js
```

Or keep the default config root and name the checkout in `config.json`:

```json
{ "runtime": { "root": "/home/me/src/jsrex" } }
```

A release binary embeds its JS tree; leave `runtime.root` unset there.

### A system node

`/etc/jsrex/config.json` for a service that runs as `www-data`:

```json
{
  "apps": "/var/lib/jsrex/apps",
  "bin": "/usr/local/bin/jsrex",
  "acme": { "production": true, "allowMismatch": false, "force": false },
  "tls": { "ktls": "off", "ktlsRx": "multishot", "ticketKey": "<64 hex chars>" }
}
```

With no `HOME` in the service environment, the state root is `/var/lib/jsrex`;
the storage root defaults to `/var/lib/jsrex/storage`.

### Migrating systemd `Environment=` drop-ins

Move every value except the two roots into `config.json`. A root service needs
neither variable:

```ini
# /etc/systemd/system/jsrex.service.d/config.conf
[Service]
Environment=JSREX_CONFIG_DIR=/etc/jsrex
Environment=JSREX_STATE_DIR=/var/lib/jsrex
```

and `/etc/jsrex/config.json`:

```json
{
  "storage": "/srv/jsrex/storage",
  "apps": "/var/lib/jsrex/apps",
  "tls": { "ktls": "eager", "ticketKey": "<64 hex chars>" },
  "engine": { "v8Flags": ["--max-old-space-size=2048"] },
  "acme": { "production": true }
}
```

Delete the old per-setting `Environment=` lines. Only
`JSREX_CONFIG_DIR` and `JSREX_STATE_DIR` remain environment variables; a service
with the default roots can drop both lines.

## App-level options

An app should read its own options from the same file, not from the environment:

```js
import { loadConfig, configValue } from 'rt:std'

const config = await loadConfig()
const apps = await configValue(['apps'], '/var/lib/jsrex/apps')
```

`loadConfig()` returns the parsed file or `{}`. `configValue(path, fallback)`
walks a dotted path and returns the fallback when the key is absent.
`appSection(name)` returns one app's object (`config.dns`, `config.auth`, …).

The per-app sections (`dns`, `auth`, `git`, `assistant`, `store`, `packages`,
`containers`, `media`, `cells`) are documented in
[app-config.md](./app-config.md).
