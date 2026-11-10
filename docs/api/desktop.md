# `rt:desktop` — clipboard, links and notifications

```js
import { readText, writeText, open, notify, OPS } from 'rt:desktop'
```

Each export is one call over `core.op('op_os_*', …)`. On a headless machine the
promise rejects; it never crashes the process.

## `readText()`

Read the clipboard's current text.

```js
const copied = await readText()
```

## `writeText(text)`

Replace the clipboard's text.

```js
await writeText('copied')
```

## `open(target)`

Open a URL or a local path with the user's default handler. Uses the XDG
`org.freedesktop.portal.OpenURI` portal, falling back to `xdg-open`.

```js
await open('https://example.com')
await open('/srv/report.pdf')
```

## `notify({ title, body })`

Send a desktop notification via `org.freedesktop.portal.Notification`, falling
back to `org.freedesktop.Notifications`.

```js
await notify({ title: 'Build', body: 'done' })
```

Fire-and-forget: a resolved promise means the notification was handed off, not
that it was displayed.

## Notes

- **X11 is the desktop API.** XWayland is the compatibility layer.
- `OPS` is the frozen op-name map, exported for tests.
- These live in the desktop profile; a headless build still exposes the module
  but every call rejects.
