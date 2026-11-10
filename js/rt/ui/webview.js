// rt:ui webview — the desktop webview surface (native, via core.op).

import { signal } from '../signals.js'
import { hasCore, OP, op } from './bridge.js'

/** Open webviews, so the per-tick flush can deliver their events as updates. */
const webviews = new Map()

const not_installed = () => false

/** Whether the `rt:ui/webview` module is installed and can open a window. */
export const available = () => {
  if (!hasCore()) return false
  // An unregistered op throwing is the capability answer when the module is
  // absent, exactly like `hasGpui`.
  try {
    return Boolean(globalThis.core.op(OP.WEBVIEW_AVAILABLE))
  } catch {
    return not_installed()
  }
}

/**
 * Open a native WebKitGTK webview window.
 *
 * The window is owned by the GTK main thread; this call posts an
 * `op_ui_webview_open` command over the runtime↔UI channel and returns at once.
 * The runtime never touches the UI synchronously.
 *
 * `events` is a signal (not an emitter): each tick the loop calls
 * `flushWebviews()`, which stores the batch of UI events delivered by the host
 * into `events.value` — one signal update per tick (the batch rule, §4).
 *
 * @param {{title?: string, width?: number, height?: number, url?: string}} [options]
 */
export function webview(options = {}) {
  const id = op(OP.WEBVIEW_OPEN, {
    title: options.title ?? 'jsrex',
    width: options.width ?? 1024,
    height: options.height ?? 768,
    url: options.url ?? null,
  })
  const events = signal([])
  webviews.set(id, events)

  const handle = {
    id,
    events,
    /** Load an HTML document string into the webview. */
    loadHtml(source) {
      op(OP.WEBVIEW_LOAD_HTML, id, source)
      return handle
    },
    /** Evaluate `source` as JavaScript in the webview. */
    eval(source) {
      op(OP.WEBVIEW_EVAL, id, source)
      return handle
    },
    /** Set the window title. */
    setTitle(title) {
      op(OP.WEBVIEW_TITLE, id, title)
      return handle
    },
    /** Close the window and stop tracking its events. */
    close() {
      webviews.delete(id)
      op(OP.WEBVIEW_CLOSE, id)
    },
  }
  return Object.freeze(handle)
}

/**
 * Deliver the tick's UI events as one signal update per webview.
 *
 * Called by the runtime loop once per tick (right after the signal drain). A
 * webview with no events is left untouched, so an idle UI produces no flushes.
 */
export function flushWebviews() {
  if (!hasCore()) return
  for (const [id, events] of webviews) {
    const arrived = op(OP.WEBVIEW_EVENTS, id)
    if (arrived && arrived.length) events.value = arrived
  }
}

if (hasCore()) {
  const previous = globalThis.__flushUi
  globalThis.__flushUi = () => {
    previous?.()
    flushWebviews()
  }
}
