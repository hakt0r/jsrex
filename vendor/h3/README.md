# Vendored `h3`

Upstream: <https://github.com/hyperium/h3>
Crate: `h3` 0.0.8 (MIT), published 2025-05-06, crates.io checksum
`10872b55cfb02a821b69dc7cf8dc6a71d6af25eb9a79662bec4a9d016056b3be`.
This is the latest release on crates.io; the upstream `master` tree consulted
was commit `43745ad87e95b0c035ac9c547aad467303213425`, which still ships the same
private `qpack` module and stateless-only connection plumbing.

The changes below are the only diff against the crates.io 0.0.8 sources.
Everything else under `src/` is byte-for-byte upstream.

## Why

`h3` 0.0.8 contains a complete RFC 9204 dynamic-table codec
(`qpack/{encoder,decoder,dynamic}.rs`) but its connection plumbing only ever
calls `encode_stateless` / `decode_stateless`. The encoder and decoder streams
are opened and then ignored. As a result no HTTP/3 connection — against our own
server or a real one — can use the dynamic table, even though both endpoints
advertise it.

There is no public hook for a third-party QPACK codec and no newer upstream
release. Options evaluated (see the task report) were rejected because they
either expose only stateless QPACK again (`qpack 0.1.0` is an export of this
same module), pull a tokio runtime into the ring path (`quiver-qpack`), or
replace the entire sans-I/O stack (`shiguredo_http3`). Vendoring the existing
codec and wiring it into the connection is the smallest change that makes
dynamic-table interop real.

## What changed

- `Cargo.toml`: upstream `[dev-dependencies]` removed (the fork is excluded from
  the workspace and its upstream tests are not run; this keeps `quinn`,
  `tokio-rustls`, `proptest` and friends out of the lock file).
- `src/lib.rs`: `qpack` is public (for codec tests) and no longer `#[allow(dead_code)]`.
- `src/qpack/mod.rs`: exports `Encoder` / `Decoder`; adds `state::QpackState`.
- `src/qpack/encoder.rs`: `Encoder::encode` also returns the uncompressed field
  size; adds `set_max_size` / `set_max_blocked`.
- `src/qpack/decoder.rs`: adds `Default` and `set_max_size` / `set_max_blocked` /
  `total_inserted`.
- `src/qpack/state.rs` (new): per-connection encoder/decoder plus pending
  encoder/decoder-stream bytes and a dynamic-block counter.
- `src/shared_state.rs`: owns the QPACK state, decodes header blocks with a
  blocked-stream retry, and wakes waiters when the decoder gains entries.
- `src/config.rs`: advertises `SETTINGS_QPACK_MAX_TABLE_CAPACITY` (4096) and
  `SETTINGS_QPACK_BLOCKED_STREAMS` (100), and parses the peer's values.
- `src/connection.rs`: flushes pending QPACK instructions on the encoder/decoder
  streams, consumes the peer's streams, and routes header/trailer
  encode/decode through the shared state.
- `src/stream.rs`: `WriteBuf::raw` carries unframed QPACK instruction bytes.
- `src/client/{connection,stream}.rs`, `src/server/{request,stream}.rs`: use the
  shared state instead of the stateless helpers.
- `src/buf.rs`, `src/shared_state.rs`, `src/qpack/dynamic.rs`,
  `src/qpack/prefix_string/decode.rs`: spell the elided return lifetime as
  `'_` (rustc's `mismatched_lifetime_syntaxes`).
- `src/qpack/{encoder,decoder}.rs`: drop `set_dynamic_table_size` and
  `stream_canceled`, the two unused instruction writers. Their `encode`
  counterparts in `src/qpack/stream.rs` are now `#[cfg(test)]`, since only the
  codec's own tests call them.
- `src/stream.rs`: drop the unused `Decode` import, rename the `tracing`-only
  binding to `_err`, and make `StreamEnd::Reset` a unit variant (its error code
  was never read). The workspace builds warning-free without allowances.

## Maintenance

This is a temporary fork. Drop it when upstream publishes a release that wires
its QPACK dynamic table into `Connection`; the public surface we use is
unchanged apart from the new `h3::qpack` exports and
`client::Connection::qpack_dynamic_blocks`, which can be removed with the fork.

License: see `LICENSE` (MIT), unchanged from upstream.
