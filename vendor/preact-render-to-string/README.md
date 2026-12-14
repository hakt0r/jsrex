# preact-render-to-string (vendored)

Pinned copy of `preact-render-to-string`, MIT licensed. This gives `rt:ui` its
server-side rendering path: `render(vnode) -> string` turns a Preact vnode tree
(the output of an htm `html` template) into HTML with no browser and no DOM
(see `CONTRACTS.md` §3).

- Package: `preact-render-to-string`
- Version: `6.8.4`
- File: `dist/index.mjs`
- SHA-256 (upstream `dist/index.mjs`): `ab392e792bb0a4b94b36065af3cdae962e0441f686831e549c325c08175118e9`
- SHA-256 (`preact-render-to-string.mjs`, vendored): `020dad1f24102afa5e336229a61f19f6df4a7e8ab7152b9d72888998911ba79e`
- SHA-256 (`LICENSE`): `f1f6a1f3170072992cfdbbd59b125a04b9e810f6d1e08bb459741f54904a3460`
- License: MIT — see `LICENSE`.

## Vendoring patch (the only change)

The upstream `dist/index.mjs` imports from the **bare** specifier `preact`.

jsrex ships no `node_modules` and takes no build step, so a bare specifier has
nowhere to resolve to. The vendored file rewrites that one specifier to a
relative path into the sibling vendored package:

```js
from "../preact/preact.mjs"
```

That is the entire diff — no other byte changed. Upstream hash and vendored hash
both appear above so the patch stays auditable. The rest of the file is
`dist/index.mjs` untouched.

To update: bump the version in `CONTRACTS.md` §5, re-vendor `dist/index.mjs`,
re-apply the one-line specifier rewrite, and refresh all three hashes here.
