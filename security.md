# Security policy

## Reporting

Report vulnerabilities privately to the maintainer — use the repository's private
security advisory if it is enabled, otherwise the contact listed on the maintainer
profile. **Do not open a public issue for an exploitable bug.** Include a
reproducer, the affected version or commit, and the impact; we will acknowledge as
soon as practical and coordinate disclosure.

## Scope

In scope: TLS handling (`rustls`, SNI, hot certificate reload), deploy tokens and
`JSRX1` bundle verification, the `dlopen` FFI boundary, and the network server
(HTTP/1.1, HTTP/2, HTTP/3, WebSocket and TURN).

## 0.1 caveat

TLS is operator-managed: certificates and keys are supplied explicitly through
`serve({ tls })`, or bound per host from a `createCertStore` directory during
deploy (`op_http_set_identities`). `rt:acme` and the gateway can order and
install certificates into that store, but the runtime does not add a separate
rotation or key-storage service, and the no-SNI default identity is fixed at
bind time. There is no sandbox (CONTRACTS §6) — treat deployed code as trusted.
