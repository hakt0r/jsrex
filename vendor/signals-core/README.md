# signals-core (vendored)

Pinned copy of `@preact/signals-core`, MIT licensed. This is the reactive core
that `rt:signals` re-exports; we do not fork its semantics — we wrap the
batch-per-drain scheduler around it (see `CONTRACTS.md` §4).

- Package: `@preact/signals-core`
- Version: `1.14.4`
- File: `dist/signals-core.mjs`
- SHA-256 (`signals-core.mjs`): `0676238240715faeb4eb8b0a329837dc06ef7f37e7103601e13af3ed309c042c`
- SHA-256 (`LICENSE`): `a11fc89e4c6b118854c7a667734a0b2e6bf2af5e45c6686de31adbccc8f3ae8d`
- License: MIT — see `LICENSE`.

To update: bump the version in `CONTRACTS.md` §5, re-vendor the `.mjs`, and
refresh both hashes here. Do not edit `signals-core.mjs` by hand.
