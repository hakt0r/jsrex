# Packages

jsrex has no package manager. A deploy bundle must be self-contained, and the
import map only renames specifiers. `jsrex add` bridges the two: it fetches an
ESM package, writes it under `vendor/`, rewrites the package's own imports to
relative local files, and adds one import-map entry.

```sh
jsrex add npm:preact@10.19.3
jsrex add jsr:@std/bytes@1
jsrex add npm:@noble/hashes@1.4.0/sha256
jsrex add https://cdn.example.com/lib.js --as lib
jsrex rm preact
```

The default target directory is the working directory; `--dir` points at a
project. `--as` overrides the bare specifier used as the map key.

## Protocols

| Specifier | Resolves through |
| --- | --- |
| `pkg`, `pkg@1`, `@scope/pkg@1` | `npm` → `https://esm.sh` |
| `npm:…` | `https://esm.sh` |
| `jsr:@scope/pkg@1` | `https://esm.sh/jsr` |
| `https://…`, `http://…` | the URL itself |
| `custom:…` | a registry you declare |

A custom protocol is a URL template with `{name}`, `{version}`, `{at}`,
`{subpath}`, `{key}` and `{spec}` placeholders. Declare it once in
`jsrex.json` at the project root:

```json
{
  "registries": {
    "acme": "https://cdn.acme.dev/{name}{at}{version}{subpath}"
  }
}
```

or per invocation with `--registry acme=https://cdn.acme.dev/{name}`.

## What lands on disk

```text
importmap.json                       ← one new entry
vendor/npm/preact@10.19.3/entry.js   ← the fetched entry, imports rewritten
vendor/npm/preact@10.19.3/…          ← every transitive module
vendor/.jsrex/vendor.json            ← provenance for `jsrex rm`
```

Every URL in the module graph is fetched once and mirrored below
`vendor/<protocol>/`. Imports become relative paths, so transitive modules need
no map entries and the bundle keeps working when the bundle root moves.

`jsrex rm <key>` deletes the tracked files, prunes empty directories, drops
the map entry and the manifest record. Re-adding a package with a new version
also removes the old version's files.
