# preact (vendored)

Pinned copy of `preact`, MIT licensed. This is the diff engine behind `js/rt/ui.js`
and nothing more: we use `preact.createElement` (exported as `h`) for the htm
templates and `preact.render` for the client mount path. We do not fork or patch
its semantics (see `CONTRACTS.md` §3).

- Package: `preact`
- Version: `11.3.0`
- File: `dist/preact.mjs`
- SHA-256 (`preact.mjs`): `948b322c19f2fe6f0e9a8ba7f893fe5336666f2c731809f108dcefe4f8b84911`
- SHA-256 (`LICENSE`): `1fe6958409c8c257a70c587a18b6f7f412b179b456630790d30b2ec9a8e4b7d4`
- License: MIT — see `LICENSE`.

The vendored `.mjs` is the upstream `dist/preact.mjs` byte-for-byte (hash above is
the upstream hash); it has no bare imports, so it needs no import map. It is
resolved by relative path (`../preact/preact.mjs`) from the other vendored files.

To update: bump the version in `CONTRACTS.md` §5, re-vendor the `.mjs`, and refresh
both hashes here. Do not edit `preact.mjs` by hand.
