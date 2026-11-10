# htm (vendored)

Pinned copy of `htm`, Apache-2.0 licensed (note: **not** MIT). This is the tagged
template engine behind `html`: it parses the template strings into a format known
as a *hast* and hands them to a hyperscript function, which for us is
`preact.h`. Plain tagged template strings, no JSX, no compiler, no build step
(see `CONTRACTS.md` §3).

- Package: `htm`
- Version: `3.1.1`
- File: `dist/htm.mjs`
- SHA-256 (`htm.mjs`): `ab33dd3f38059b9be4d5f5350128eefb2356639c4e0bbe9d9e8b3ba75847e9e4`
- SHA-256 (`LICENSE`): `740725f7252e750af735d0028cc534970772f513331e9f68150fede8fb3ce00f`
- License: Apache-2.0 — see `LICENSE`.

The vendored `.mjs` is the upstream `dist/htm.mjs` byte-for-byte (hash above is
the upstream hash); its only export is the default `htm` function and it has no
imports, so it needs no import map. `js/rt/ui.js` binds it to `preact.h`.

To update: bump the version in `CONTRACTS.md` §5, re-vendor the `.mjs`, and
refresh both hashes here. Do not edit `htm.mjs` by hand.
