# `rt:auth` — Linux-PAM authentication

Linux-PAM as a runtime capability: one call authenticates a user, one opens the
PAM session that registers with logind, and one closes it. There is no helper
process, socket or setuid binary.

```js
import { available, verify, openSession, closeSession, SERVICE } from 'rt:auth'

if (!available()) throw new Error('no PAM on this system')

const result = await verify({ user: 'user1', password })
if (result.ok === false) console.log(result.name, result.message)

const opened = openSession({ user: 'user1', tty: '/dev/tty1', display: ':0' })
if (opened.ok) closeSession(opened.id)
```

## `available()`

Whether Linux-PAM can be opened on this system. `libpam` is loaded at call time,
so a system without PAM still loads the module and answers `false`. The native
side answers `op_auth_probe`.

```js
if (available()) show_login_prompt()
```

## `SERVICE`

The default PAM service name, `'dominux'`, matching `/etc/pam.d/dominux`. Pass an
explicit `service` to override it.

## `verify({ user, password, service = SERVICE })`

Authenticate `user` and run the account checks. Resolves to
`{ ok, code, name, message }`, where `name` is the stable `PAM_*` spelling and
`message` is what `pam_strerror` reported.

```js
const outcome = await verify({ user: 'user1', password })
if (!outcome.ok) deny(outcome.code, outcome.name, outcome.message)
```

A denied password is a value with `ok: false`, not an exception. An exception
means the capability is unusable (PAM missing or a dead handle). The call is
async because a PAM stack can block for seconds; it runs off the event loop, so
a greeter keeps painting while it waits.

## `openSession({ user, service = SERVICE, tty = '', display = '' })`

Synchronous. Opens a PAM session in this process and returns
`{ ok, id, code, name, message, env }`. `env` is the PAM environment as
`[[key, value]]` pairs from `pam_getenvlist`, including `XDG_SESSION_ID` from
`pam_systemd`. Empty `tty` and `display` are omitted by the native side.

```js
const opened = openSession({ user: 'user1', tty: '/dev/tty1', display: ':0' })
if (opened.ok) console.log(opened.env)
```

Open the session in the process that will own it so `pam_systemd` registers the
session's own pid, and merge the returned `env` pairs into that process's
environment. The session table is per-thread.

## `closeSession(id)`

Synchronous. Closes a session opened by `openSession` in this process. Call it
on the same thread that opened the session and before that process exits.
Returns `{ ok, code, name, message }`.

```js
closeSession(opened.id)
```

## Notes

- The native side is `rt-auth` (`crates/rt-auth`) with four ops:
  `op_auth_probe`, `op_auth_verify`, `op_auth_session_open` and
  `op_auth_session_close`.
- Only call `verify` from a process allowed to authenticate (for example a
  greeter running as root), and give the service its own `/etc/pam.d/<service>`
  file.
- The native copy of the password is wiped when the call returns; V8's string
  storage is outside the crate's reach.
- Without the runtime bridge, every call throws a `needs the jsrex runtime`
  error.
