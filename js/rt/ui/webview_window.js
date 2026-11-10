// rt:ui/webview — the shared widget API over a WebKitGTK webview window.

import { effect, signal } from '../signals.js'
import { toHtml, toNative } from './scene.js'
import { available, webview } from './webview.js'

export { available }
export { Button, Column, Divider, Label, Row, Spacer } from './widgets.js'

const broken = () => null

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return broken()
  }
}

const page_event = (event) => {
  if (event.type !== 'message') return event
  return parse(event.data)
}

const normalize = (batch) => batch.map(page_event).filter(Boolean)

export class Window {
  constructor(options = {}) {
    this.options = options
    this.id = null
    this.handle = null
    this.handlers = new Map()
    this.events = signal([])
    this.stop = null
  }

  open() {
    if (this.handle) return this
    this.handle = webview(this.options)
    this.id = this.handle.id
    this.stop = effect(() => {
      const batch = this.handle.events.value
      if (!batch.length) return
      const events = normalize(batch)
      this.events.value = events
      this.dispatch(events)
    })
    return this
  }

  render(tree) {
    this.open()
    const { scene, handlers } = toNative(tree)
    this.handlers = handlers
    this.handle.loadHtml(toHtml(scene, { bridge: true }))
    return this
  }

  dispatch(events) {
    for (const event of events) {
      if (event.type === 'click') {
        const handler = this.handlers.get(event.id)
        if (typeof handler === 'function') handler()
      }
      if (event.type === 'closed') this.close()
    }
  }

  setTitle(title) {
    this.handle?.setTitle(title)
    return this
  }

  close() {
    if (!this.handle) return this
    this.stop?.()
    this.stop = null
    this.handle.close()
    this.handle = null
    this.id = null
    return this
  }
}
