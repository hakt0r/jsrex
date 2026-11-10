# preact (vendored)

Pinned copy of `preact`, MIT licensed. This is the diff engine behind `js/rt/ui.js`
and nothing more: we use `preact.createElement` (exported as `h`) for the htm
templates and `preact.render` for the client mount path. We do not fork or patch
its semantics (see `CONTRACTS.md` §3).

- Package: `preact`
- Version: `11.0.1`
- File: `dist/preact.mjs`
- SHA-256 (`preact.mjs`): `3a3201e9ccef7d30ef1273427f1b17ef8323e464b2c8d73b4fd5636af730433e`
- SHA-256 (`LICENSE`): `1fe6958409c8c257a70c587a18b6f7f412b179b456630790d30b2ec9a8e4b7d4`
- License: MIT — see `LICENSE`.

The vendored `.mjs` is the upstream `dist/preact.mjs` byte-for-byte (hash above is
the upstream hash); it has no bare imports, so it needs no import map. It is
resolved by relative path (`../preact/preact.mjs`) from the other vendored files.

To update: bump the version in `CONTRACTS.md` §5, re-vendor the `.mjs`, and refresh
both hashes here. Do not edit `preact.mjs` by hand.
