# jsrex site

The public homepage at <https://hakt0r.github.io/jsrex/>. Plain HTML,
hand-written CSS and one tiny vanilla ESM module. No CDN, no webfonts, no
framework, no telemetry, no third-party requests.

## Files

| File | Role |
| --- | --- |
| `index.html` | the page: hero, emblems, quickstart, code tabs, features, benchmarks, honest limits, links, footer |
| `styles.css` | the whole visual system |
| `site.js` | copy buttons, code tabs and the dino tagline easter egg; progressive enhancement only |
| `assets/logo.svg`, `assets/logo.png` | the jsrex logo, copied in so the published tree is self-contained |
| `assets/bench/` | benchmark charts copied from `docs/benchmarks/` |

Everything uses relative URLs so the page works at
`https://hakt0r.github.io/jsrex/` and under any custom domain root. The page
renders and reads fine with JavaScript disabled; the copy buttons and tabs are
hidden until `site.js` runs.

## Publish

`scripts/publish-site.sh` stages `site/` in a temporary repository with
`.nojekyll`, creates one commit and force-pushes it to `gh-pages` on the
`github` remote. The working tree and `master` are never touched.

```sh
sh scripts/publish-site.sh             # build + push to github/gh-pages
sh scripts/publish-site.sh --dry-run   # stage, list files, skip the push
sh scripts/publish-site.sh --url URL   # push somewhere explicit (CI)
```

GitHub Pages must be configured once for the repository:
Settings → Pages → Build and deployment → Source: **Deploy from a branch**,
Branch: **gh-pages**, folder **/ (root)**. `gh-pages` is generated; edit
`site/` and republish instead.
