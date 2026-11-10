// rt:ui bridge — the op names and the single `core.op` seam.

// Op names this module owns (frozen; keep in sync with `rt-ui`'s `ops`).
export const OP = Object.freeze({
  SSR: 'op_ui_ssr',
  WEBVIEW_AVAILABLE: 'op_ui_webview_available',
  WEBVIEW_OPEN: 'op_ui_webview_open',
  WEBVIEW_LOAD_HTML: 'op_ui_webview_load_html',
  WEBVIEW_EVAL: 'op_ui_webview_eval',
  WEBVIEW_TITLE: 'op_ui_webview_title',
  WEBVIEW_CLOSE: 'op_ui_webview_close',
  WEBVIEW_EVENTS: 'op_ui_webview_events',
  PACK: 'op_ui_pack',
})

/** Whether the jsrex runtime bridge (`core.op`) is available. */
export function hasCore() {
  return Boolean(globalThis.core) && typeof globalThis.core.op === 'function'
}

// The single JS↔native bridge. `core` is injected by rt-core.
export function op(name, ...args) {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') {
    throw new Error(
      `rt:ui: "${name}" needs the jsrex runtime (core.op is unavailable). ` +
        'This module only runs inside jsrex; Deno is an interim test host for pure JS.',
    )
  }
  return core.op(name, ...args)
}
