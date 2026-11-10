// rt:ui — the UI surface (contracts.md §2, §3; Track J).
//
//   import { html, render, mount, webview } from 'rt:ui'
//
// Preact is vendored as the diff engine and nothing more (CONTRACTS §3):
//   * `html` is a plain htm tagged template bound to `preact.h`; `.jsx` is also
//     supported (transformed inside the runtime's loader — ADR-0003), with no
//     external build step either way.
//   * `render` is server-side rendering via vendored `preact-render-to-string`:
//     it turns a vnode tree (the result of an `html` template) into an HTML
//     string with no browser and no DOM.
//   * `mount` is the client path: it renders into a container and keeps a page
//     rendered from signals live by running each diff inside one `effect()`, so
//     a signal read during render re-renders when it changes.
//
// Plain ESM: no TypeScript, no build step, no Node.
//
// The only JS↔native bridge is `core.op(name, ...args)` (CONTRACTS §3). The op
// names below are owned by the Rust `rt-ui` crate (`crates/rt-ui/src/lib.rs`);
// `rt-core` registers them with the engine, and this file just names and shapes
// them. GTK must own the main thread, so the webview lives on the UI thread and
// this module only ever *posts commands* to it — it never calls into the runtime
// synchronously from the UI side.
//
// The loader maps `rt:ui` to this file (rt-core::module_path); the surface is
// split by concern under `js/rt/ui/`, and this file is the barrel that pins the
// `rt:ui` export name-set.

import { OP } from './ui/bridge.js'
import { Fragment, h, html, render } from './ui/template.js'
import { mount } from './ui/mount.js'
import { flushWebviews, webview } from './ui/webview.js'
import { pack } from './ui/pack.js'
import { available as gpuiAvailable, Window as GpuiWindow } from './ui/gpui.js'
import { available as webviewAvailable, Window as WebviewWindow } from './ui/webview_window.js'
import { Button, Column, Divider, Label, Row, Spacer } from './ui/widgets.js'

const no_backend = () => {
  throw new Error('rt:ui: no UI backend is installed (add rt:gpui or rt:ui/webview)')
}

const backend_for = (options = {}) => {
  if (options.backend === 'gpui') return GpuiWindow
  if (options.backend === 'webview') return WebviewWindow
  if (gpuiAvailable()) return GpuiWindow
  if (webviewAvailable()) return WebviewWindow
  return no_backend()
}

export class Window {
  constructor(options = {}) {
    return new (backend_for(options))(options)
  }
}

export {
  gpuiAvailable as hasGpui,
  webviewAvailable as hasWebview,
  Button,
  Column,
  Divider,
  flushWebviews,
  Fragment,
  h,
  html,
  Label,
  mount,
  OP,
  pack,
  render,
  Row,
  Spacer,
  webview,
}
