# `rt:secrets` — encrypted secret storage

One AES-256-GCM store in `$JSREX_STATE_DIR/secrets.json` (mode 0600). The master
key is wrapped by `systemd-creds`, the desktop keyring, or a 0600 file. Values
never enter environment variables.

```js
import { createSecrets, PROVIDERS } from 'rt:secrets'
```

## `createSecrets(options = {})`

```js
const secrets = createSecrets()

await secrets.set('github.token', token)
const value = await secrets.get('github.token')
await secrets.remove('github.token')
```

### Options

| Key | Meaning |
| --- | --- |
| `provider` | Force a backend for a new store |
| `op` | Inject the op bridge (tests) |

`PROVIDERS` lists the valid values: `systemd/user`, `systemd/system`, `desktop`,
`file`, `plaintext`. An existing store always keeps the scope it was written
with; `provider` only affects a new store.

### Methods

| Method | Result |
| --- | --- |
| `info()` | Store metadata and the active provider |
| `list({ decrypt })` | Names, optionally with decrypted values |
| `get(name)` | The value, or `null` |
| `set(name, value)` | Encrypt and persist |
| `remove(name)` | Delete |
| `migrate(target)` | Re-wrap under another provider |

```js
const { provider, path } = await secrets.info()
const names = await secrets.list()
```

## CLI

The same store is available from the shell:

```sh
jsrex secrets info
jsrex secrets list
jsrex secrets get github.token
jsrex secrets set github.token --stdin
jsrex secrets rm github.token
jsrex secrets migrate systemd/system
```

See [secrets](../deploy/secrets.md) for provider selection and deployment notes.

## Notes

- `plaintext` exists for a constrained environment and is opt-in only. Prefer
  `systemd/system` on a server and `desktop` on a workstation.
- The store is a file, not a daemon; concurrent writers are serialized by the
  runtime.
- Deploy tokens are sealed here, not written to a scratch file.
