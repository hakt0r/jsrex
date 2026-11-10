# preact-render-to-string (vendored)

Pinned copy of `preact-render-to-string`, MIT licensed. This gives `rt:ui` its
server-side rendering path: `render(vnode) -> string` turns a Preact vnode tree
(the output of an htm `html` template) into HTML with no browser and no DOM
(see `CONTRACTS.md` §3).

- Package: `preact-render-to-string`
- Version: `6.8.1`
- File: `dist/index.mjs`
- SHA-256 (upstream `dist/index.mjs`): `488b86a50e7a4c93ea6cff542d6b119f389161f80336aca23fb7b0dd1d642211`
- SHA-256 (`preact-render-to-string.mjs`, vendored): `5bd674b359d02c87bab9b0cf56e487133b634582128b7f7a5901c5388f104f60`
- SHA-256 (`LICENSE`): `f1f6a1f3170072992cfdbbd59b125a04b9e810f6d1e08bb459741f54904a3460`
- License: MIT — see `LICENSE`.

## Vendoring patch (the only change)

The upstream `dist/index.mjs` opens with a **bare** import:

```js
import { h, Fragment, options } from "preact";
```

jsrex ships no `node_modules` and takes no build step, so a bare specifier has
nowhere to resolve to. The vendored file rewrites that one specifier to a
relative path into the sibling vendored package:

```js
import { h, Fragment, options } from "../preact/preact.mjs";
```

That is the entire diff — no other byte changed. Upstream hash and vendored hash
both appear above so the patch stays auditable. The rest of the file is
`dist/index.mjs` untouched.

To update: bump the version in `CONTRACTS.md` §5, re-vendor `dist/index.mjs`,
re-apply the one-line specifier rewrite, and refresh all three hashes here.
