// rt:auth — Linux-PAM as a runtime capability (contracts.md §2, §3).
//
//   import { available, verify, openSession, closeSession } from 'rt:auth'
//
//   if (!available()) throw new Error('no PAM on this system')
//   const result = await verify({ user: 'user1', password })
//   if (result.ok === false) show_error(result.message)
//
// The native side is `rt-auth` (`crates/rt-auth`): one greeter call
// authenticates, one opens the PAM session that registers with logind, and one
// closes it. No helper process, no socket, no setuid binary.
//
// A denied password is a value, not an exception: `verify` resolves to
// `{ ok: false, code, name, message }` with `name` a stable `PAM_*` spelling.
// An exception means the capability is unusable (PAM missing, a dead handle).
//
// `verify` is async because a PAM stack can block for seconds; it runs on the
// blocking pool, so a greeter keeps painting while it waits. `openSession` and
// `closeSession` are synchronous: they belong to the process that owns the
// session, run once at start and exit, and the session table is per-thread.
// Open the session in the process that will own it, so `pam_systemd` registers
// the session's own pid, and merge the returned `env` pairs (`XDG_SESSION_ID`
// and friends) into that process's environment.

const OP = Object.freeze({
  PROBE: 'op_auth_probe',
  VERIFY: 'op_auth_verify',
  OPEN: 'op_auth_session_open',
  CLOSE: 'op_auth_session_close',
})

/** The service name of the `/etc/pam.d/dominux` file the display manager ships. */
export const SERVICE = 'dominux'

const call = (name, ...args) => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(`rt:auth: "${name}" needs the jsrex runtime (core.op is unavailable)`)
  }
  return core.op(name, ...args)
}

/** Whether Linux-PAM can be opened on this system. */
export const available = () => call(OP.PROBE)

/** Authenticate `user` and run the account checks. Resolves to an outcome. */
export const verify = ({ user, password, service = SERVICE }) =>
  call(OP.VERIFY, service, user, password)

/**
 * Open a PAM session in this process.
 *
 * `tty` and `display` are optional; the native side skips them when empty.
 * Returns `{ ok, id, code, name, message, env }`.
 */
export const openSession = ({ user, service = SERVICE, tty = '', display = '' }) =>
  call(OP.OPEN, service, user, tty, display)

/** Close a session opened by `openSession` in this process. */
export const closeSession = (id) => call(OP.CLOSE, id)
