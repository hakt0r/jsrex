// rt:ui template — htm templates and server-side rendering.

import { h, Fragment } from '../../../vendor/preact/preact.mjs'
import renderToString from '../../../vendor/preact-render-to-string/preact-render-to-string.mjs'
import htm from '../../../vendor/htm/htm.mjs'

/** `preact.h` / `Fragment`, re-exported as the JSX pragma target and for hand-built vnodes. */
export { h, Fragment }

/** htm tagged template bound to `preact.h`: `` html`<h1>${name}</h1>` ``. */
export const html = htm.bind(h)

/**
 * Server-side render a vnode tree (typically an `html` result) to an HTML
 * string. Pure JS: no DOM, no browser, no engine.
 *
 * Signals interpolated as values are read once, at render time. To render a
 * signal's live value, read it in the template: `` html`<h1>${count.value}</h1>` ``.
 */
export function render(vnode) {
  return renderToString(vnode)
}
