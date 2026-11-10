// rt:ui mount — the live client path.

import { h, render as preactRender } from '../../../vendor/preact/preact.mjs'
import { effect } from '../signals.js'

/**
 * Mount a component into `container` and keep it live.
 *
 * `render(Component, props?)` installs one long-lived `effect()` and draws the
 * component inside it: every signal read while the tree renders subscribes the
 * effect, so a signal change re-runs the component and Preact diffs the result
 * (one paint per change; one per `batch()`). Read `.value` inside the template
 * or component body — interpolating a signal *object* is a server-side (SSR)
 * convenience and does not work in the DOM path.
 *
 * The component must be a function, not a pre-built vnode: a vnode is built once
 * and Preact would treat the identical object as unchanged, so the page would
 * freeze. A component is re-invoked each draw, which is what keeps it live.
 *
 *   const count = signal(0);
 *   const App = () => html`<button onClick=${() => count.value++}>${count.value}</button>`;
 *   const ui = mount(document.body).render(App);
 *   // ... later
 *   ui.dispose();
 */
export function mount(container) {
  if (!container) throw new TypeError('rt:ui: mount(container) requires a container')
  let component = null
  let props = null
  let stop = null

  // Runs inside one effect for the mount's lifetime. A fresh vnode is built each
  // draw so Preact re-invokes the component; signal reads in the tree subscribe
  // this effect, and a change re-runs it (one diff — the batch rule, §4).
  function draw() {
    preactRender(h(component, props), container)
  }

  const handle = {
    container,
    render(Component, properties = null) {
      if (typeof Component !== 'function') {
        throw new TypeError(
          'rt:ui: mount().render(Component) takes a component function; ' +
            'a pre-built vnode would not stay live.',
        )
      }
      component = Component
      props = properties
      if (stop) draw()
      else stop = effect(draw)
      return handle
    },
    dispose() {
      if (stop) {
        stop()
        stop = null
      }
      if (component) preactRender(null, container)
      component = null
      props = null
    },
  }
  return Object.freeze(handle)
}
