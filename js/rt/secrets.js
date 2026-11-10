// rt:secrets — encrypted secret storage (contracts.md §2, §3).
//
//   import { createSecrets } from 'rt:secrets'
//   const secrets = createSecrets()
//   await secrets.set('github.token', token)
//
// Every call is a thin shell over `core.op(name, ...args)`; the native side is
// `rt-secrets` (`crates/rt-secrets`). Values live in
// `$JSREX_STATE_DIR/secrets.json` (0600) and are sealed with AES-256-GCM under
// a master key wrapped by systemd-creds, the desktop keyring, or a 0600 file.

const OP = Object.freeze({
  INFO: 'op_secret_info',
  LIST: 'op_secret_list',
  GET: 'op_secret_get',
  SET: 'op_secret_set',
  REMOVE: 'op_secret_remove',
  MIGRATE: 'op_secret_migrate',
})

export const PROVIDERS = Object.freeze([
  'systemd/user',
  'systemd/system',
  'desktop',
  'file',
  'plaintext',
])

function defaultOp(name, ...args) {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(`rt:secrets: "${name}" needs the jsrex runtime (core.op is unavailable)`)
  }
  return core.op(name, ...args)
}

/**
 * A secret store bound to the runtime's state directory.
 *
 * `provider` forces a backend for a new store (`systemd/user`,
 * `systemd/system`, `desktop`, `file`, `plaintext`); an existing store always
 * keeps the scope it was written with. `op` is injectable for tests.
 */
export function createSecrets(options = {}) {
  const op = options.op ?? defaultOp
  const provider = options.provider ?? ''

  return {
    info: () => op(OP.INFO, provider),
    list: (listOptions = {}) => op(OP.LIST, Boolean(listOptions.decrypt), provider),
    get: (name) => valueOf(op(OP.GET, name, provider)),
    set: (name, value) => op(OP.SET, name, value, provider),
    remove: (name) => op(OP.REMOVE, name, provider),
    migrate: (target) => op(OP.MIGRATE, target, provider),
  }
}

function valueOf(reply) {
  return reply && typeof reply === 'object' && 'value' in reply ? reply.value : reply
}
