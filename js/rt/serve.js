// rt:serve — the compile binder, re-exported as an `rt:` module.
//
// The engine arms the binder only in a compiled program (`Runtime::set_binder`,
// set by `jsrex compile`); under `jsrex run` and `jsrex deploy` it is never
// imported. `bindEntry(namespace)` binds an entry that exports `fetch` (or
// `create`) on the address the program's own configuration names, leaves a
// program that already serves alone, and returns `{ ok, host, port }` or the
// reason it could not bind.

export { bindEntry } from './serve/binder.js'
