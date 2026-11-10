// rt:acme — certificate issuance shared by `jsrex serve` and deploy nodes.
//
// One engine, two challenge families: HTTP-01 (an ephemeral listener or an
// existing webroot) and DNS-01 (an operator hook or in-process callbacks). The
// cache is keyed by `(ACME directory, sorted name set)`, so staging and
// production never overwrite each other.

export { acmeCertificate, challengeType } from './acme/engine.js'
export { webrootProvider } from './acme/challenge.js'
