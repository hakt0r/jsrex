// rt:dev — the API behind `jsrex serve`.
//
// The CLI only resolves flags; everything a dev server does lives here. This
// keeps `jsrex serve` the same shape as `jsrex run`: the entry is explicit, the
// server is a property, and TLS is a resolved option rather than a mode.

export { createDevServer } from './dev/server.js'
export { localCertificate } from './dev/local-tls.js'
export { acmeCertificate } from './dev/acme.js'
export { trustLocalCa, untrustLocalCa } from './dev/trust.js'
export { defaultTlsDir } from './dev/paths.js'
