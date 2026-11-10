# `rt:jsx` — the in-loader JSX transform

JSX is first-class with **no external build step**: the runtime's ESM loader
transforms `.jsx` before V8 sees the source, using the automatic runtime.

```jsx
// App.jsx
export default () => <h1 class="title">Hello</h1>
```

The loader emits imports from `rt:ui/jsx-runtime`. `.jsx` files only; an
extensionless `./App` or a missing `./App.js` resolves to `App.jsx`. TypeScript
syntax is a hard error — there is no type stripping.

## `transform(source, name, importSource)`

The same transform for app code that serves `.jsx` to a browser.

```js
import { transform } from 'rt:jsx'

const code = await transform(
  'export default () => <p>hi</p>',
  'inline.jsx',
  '',                       // optional runtime import prefix
)
```

| Argument | Meaning |
| --- | --- |
| `source` | The JSX source |
| `name` | A filename for diagnostics |
| `import_source` | Replaces the automatic runtime prefix |

## Automatic runtime

The generated module imports:

```js
import { jsx as _jsx, jsxs as _jsxs, Fragment as _Fragment } from 'rt:ui/jsx-runtime'
```

You do not import the runtime yourself in a `.jsx` file.

## Notes

- `html` from [`rt:ui`](./ui.md) remains the zero-transform path. JSX is for
  apps that prefer it, not a requirement.
- Because the transform is in the loader, `jsrex run app.jsx` and
  `jsrex test '**/*.jsx'` just work.
- TypeScript syntax (`: string`, interfaces, enums) is rejected at load time.
