# signals-core (vendored)

Pinned copy of `@preact/signals-core`, MIT licensed. This is the reactive core
that `rt:signals` re-exports; we do not fork its semantics — we wrap the
batch-per-drain scheduler around it (see `CONTRACTS.md` §4).

- Package: `@preact/signals-core`
- Version: `1.15.0`
- File: `dist/signals-core.mjs`
- SHA-256 (`signals-core.mjs`): `3aa112f61e73e4374105f40333b7f6206c7d40d1040d4df1b6e5b71ae1469475`
- SHA-256 (`LICENSE`): `a11fc89e4c6b118854c7a667734a0b2e6bf2af5e45c6686de31adbccc8f3ae8d`
- License: MIT — see `LICENSE`.

To update: bump the version in `CONTRACTS.md` §5, re-vendor the `.mjs`, and
refresh both hashes here. Do not edit `signals-core.mjs` by hand.
