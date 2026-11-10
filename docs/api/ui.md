# `rt:ui` — templates, SSR, live mounting and webviews

Preact is vendored as the diff engine and nothing more. `html` is htm bound to
`preact.h`; `.jsx` is transformed inside the loader (no external build step).

```js
import { html, render, mount, webview, pack, h, Fragment } from 'rt:ui'
```

## `html` tagged template

```js
import { html, render } from 'rt:ui'

const page = html`<h1>Hello ${name}</h1>`
const text = render(page)   // '<h1>Hello world</h1>'
```

A signal interpolated as a value is read once at render time. Read `.value`
explicitly for the live value: `` html`<h1>${count.value}</h1>` ``.

## render

```js
render(vnode)
```

Turns a vnode tree into an HTML string. Pure JS: no DOM, no browser.

```js
serve(3000, () => new Response(render(html`<p>${message}</p>`), {
  headers: { 'content-type': 'text/html; charset=utf-8' },
}))
```

## mount

```js
mount(container)
```

The live client path.

```js
import { signal } from 'rt:std'
import { html, mount } from 'rt:ui'

const count = signal(0)
const App = () => html`
  <button onClick=${() => (count.value += 1)}>${count.value}</button>
`

const ui = mount(document.body).render(App)
// ...
ui.dispose()
```

`render` installs one long-lived `effect`; every signal read while the tree
renders subscribes it, so a change re-runs the component and Preact diffs the
result — one paint per change, one per `batch()`.

The component must be a **function**, not a pre-built vnode: a vnode is built
once, and Preact would treat the identical object as unchanged. A component is
re-invoked each draw.

| Member | Meaning |
| --- | --- |
| `.render(Component, props?)` | Draw or redraw |
| `.dispose()` | Stop the effect and clear the container |

## `webview(options)` — desktop

Open a native WebKitGTK window. It lives on the GTK main thread; this call posts
a command and returns at once.

```js
import { webview } from 'rt:ui'

const win = webview({ title: 'Tool', width: 900, height: 700 })
  .loadHtml('<h1>hi</h1>')

win.events.subscribe((batch) => {
  for (const event of batch) console.log(event)
})
```

| Member | Meaning |
| --- | --- |
| `.events` | Signal holding the tick's UI events |
| `.loadHtml(source)` | Load a document string |
| `.eval(source)` | Evaluate JS in the webview |
| `.setTitle(title)` | Set the window title |
| `.close()` | Close the window |

`flushWebviews()` delivers the tick's events; the runtime loop calls it. It is
exported for tests.

## `pack(entry, options)`

Package a module into a self-contained executable (native `op_ui_pack`).
Resolves to the output path.

## Widget API and native windows

The same widget tree renders either in the WebKitGTK webview or in a native
GPUI window. The constructors are identical; only `Window` differs by backend.

```js
import { Window, Column, Row, Label, Button, Spacer, Divider } from 'rt:ui/gpui'

const win = new Window({ title: 'Hello', width: 480, height: 320, background: '#101418' })
win.render(
  Column({ gap: 12, padding: 24, background: '#101418' },
    Label({ text: 'Hello from GPUI', size: 28, color: '#e6edf3', bold: true }),
    Row({ gap: 8 },
      Button({ label: 'Click me', onClick: () => console.log('clicked') }),
    ),
    Spacer(),
    Divider({ color: '#30363d' }),
  ),
)
```

| Import | Backend |
| --- | --- |
| `rt:ui/gpui` | native window, drawn by the downloadable `rt:gpui` module |
| `rt:ui/webview` | WebKitGTK; the same tree is turned into HTML, clicks come back over the page bridge (`rt:ui/webview` module) |
| `rt:ui` | GPUI when installed, else the webview, else it throws; force it with `{ backend: 'gpui' \| 'webview' }` |

`hasGpui()` reports whether the native backend is available. Container props:
`gap, padding, background, border, radius, width, height, grow, align, justify`;
`Label`: `text, size, color, bold, wrap`; `Button`: `label, onClick, size,
color, background, padding, radius, bold`. Colors are `#rrggbb`.

Both backends own their UI thread: the runtime posts commands and drains
`onClick` events once per tick, so a slow paint never blocks the event loop.
They are desktop-only and skipped when modules are cross-compiled. A compiled
app records the module it imports: `rt:ui/gpui` pulls `rt:gpui`, and
`rt:ui/webview` is its own module (`rt:ui` itself stays GTK-free and headless).

Both backends host several windows per process. Commands carry a window id and
each tick drains only the events for the window it asks about, so two windows
never cross-deliver clicks.

`rt:gpui` links the host windowing stack: Vulkan (`libvulkan`),
fontconfig/freetype, `libxkbcommon`, and `libxkbcommon-x11` (or the Wayland
client libraries). `rt:ui/webview` needs GTK 3 and WebKitGTK ≥ 2.40. When a
library is missing the module is skipped exactly like any other unavailable
capability, `hasGpui()`/`hasWebview()` return false, and `Window` picks the
other backend (or throws when neither is installed).

## `h`, `Fragment`

`preact.h` and `Fragment`, re-exported as the JSX pragma target and for
hand-built vnodes.

## Notes

- `OP` is the frozen op-name map from `rt-ui`, exported for tests and for the
  bridge; applications should not call `core.op` themselves.
- `rt:ui` is desktop-only for `webview`; `html`, `render` and `mount` are pure JS
  and work headless.
- `rt:std` does not re-export `rt:ui`; import `html` from `rt:ui` directly.
- JSX uses the automatic runtime from `rt:ui/jsx-runtime`; see
  [`rt:jsx`](./jsx.md).
