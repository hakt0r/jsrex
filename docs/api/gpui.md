# `rt:gpui` — native GPUI windows

The native desktop backend behind the shared widget API. `rt:ui/gpui` exposes
the same surface through the UI barrel; `rt:gpui` is the direct specifier for an
app that pins the GPUI backend. It is desktop-only and needs the `rt:gpui`
module.

```js
import { available, Window, Column, Row, Label, Button, Spacer, Divider } from 'rt:gpui'

if (available()) {
  const win = new Window({ title: 'Hello', width: 480, height: 320, background: '#101418' })
  win.render(
    Column({ gap: 12, padding: 24 },
      Row({ gap: 8 },
        Label({ text: 'Hello', size: 24, bold: true }),
        Button({ label: 'Click', onClick: () => console.log('clicked') }),
      ),
      Spacer(),
      Divider(),
    ),
  )
  win.setTitle('Updated')
}
```

## `available()`

Returns whether the native GPUI backend can display a window. Returns `false`
when the runtime bridge is missing or the `rt:gpui` module is not installed
instead of throwing, so it is safe to feature-detect. `hasGpui()` from
[`rt:ui`](./ui.md) reports the same capability.

## `Window`

```js
const win = new Window(options)
```

Options: `title` (default `'jsrex'`), `width` (default `1024`), `height` (default
`768`) and optional `background`.

| Member | Meaning |
| --- | --- |
| `.open()` | Open the native window if it is not open; returns the window |
| `.render(tree)` | Open if needed and send the widget tree; returns the window |
| `.setTitle(title)` | Update the title when the window is open; returns the window |
| `.close()` | Close the window and clear its id |
| `.events` | Signal holding the tick's UI events |
| `.onKey(handler)` | Called with `{ type: 'key', key, ctrl, alt, shift, meta }` for each key down |
| `.id` | Native window id, `null` before `open()` |

Click handlers are recorded per window and invoked while the runtime drains UI
events, once per tick; a slow paint never blocks the event loop. Several windows
can live in one process and events never cross-deliver between them.

## Widget constructors

The tree is plain data shared with [`rt:ui`](./ui.md):

| Constructor | Props |
| --- | --- |
| `Column(props, ...children)` / `Row(props, ...children)` | Layout keys below |
| `Label(props)` | `text`, `size`, `color`, `bold`, `wrap` |
| `Button(props)` | `label`, `onClick`, `size`, `color`, `background`, `padding`, `radius`, `bold` |
| `Spacer()` | Flex spacer |
| `Divider(props)` | Optional `color`, `background`, `height` |

Layout keys: `gap`, `padding`, `background`, `border`, `radius`, `width`,
`height`, `grow`, `align`, `justify`. Colors are `#rrggbb`; numbers are pixels.

## `quit()`

Ask the GPUI backend to quit its window loop (`op_gpui_quit`).

## `flushGpui()`

Drain pending UI events for every open window and dispatch click handlers. The
runtime loop calls it each tick; it is exported for tests and custom loops.

## Notes

- The shared scene builder assigns numeric button ids, strips functions from the
  JSON payload and keeps `onClick` handlers in JS.
- Missing host libraries (Vulkan, fontconfig/freetype, xkbcommon) make the module
  unavailable rather than failing startup; feature-detect with `available()`.
- See [`rt:ui`](./ui.md) for the backend chooser, SSR and the WebKitGTK webview.
