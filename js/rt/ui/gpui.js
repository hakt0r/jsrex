// rt:ui/gpui — the native GPUI backend behind the shared widget API.

import { signal } from '../signals.js'
import { op } from './bridge.js'
import { toNative, toWindowOptions } from './scene.js'

export { Button, Column, Divider, Label, Row, Spacer } from './widgets.js'

const OPS = Object.freeze({
  AVAILABLE: 'op_gpui_available',
  OPEN: 'op_gpui_open',
  RENDER: 'op_gpui_render',
  TITLE: 'op_gpui_title',
  EVENTS: 'op_gpui_events',
  CLOSE: 'op_gpui_close',
  QUIT: 'op_gpui_quit',
})

const windows = new Map()

const not_installed = () => false

export const available = () => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') return false
  // The rt:gpui module may not be installed; an unregistered op throwing is the
  // capability answer here, not a failure.
  try {
    return Boolean(core.op(OPS.AVAILABLE))
  } catch {
    return not_installed()
  }
}


export class Window {
  constructor(options = {}) {
    this.options = options
    this.id = null
    this.handlers = new Map()
    this.key_handler = null
    this.events = signal([])
  }

  onKey(handler) {
    this.key_handler = handler
    return this
  }

  open() {
    if (this.id !== null) return this
    this.id = op(OPS.OPEN, JSON.stringify(toWindowOptions(this.options)))
    windows.set(this.id, this)
    return this
  }

  render(tree) {
    this.open()
    const { scene, handlers } = toNative(tree)
    this.handlers = handlers
    op(OPS.RENDER, this.id, JSON.stringify(scene))
    return this
  }

  setTitle(title) {
    if (this.id !== null) op(OPS.TITLE, this.id, title)
    return this
  }

  close() {
    if (this.id === null) return this
    windows.delete(this.id)
    op(OPS.CLOSE, this.id)
    this.id = null
    return this
  }
}

export const quit = () => op(OPS.QUIT)

const broken_batch = () => []

const decode_batch = (raw) => {
  if (Array.isArray(raw)) return raw
  if (typeof raw !== 'string' || raw === '') return []
  try {
    return JSON.parse(raw)
  } catch {
    return broken_batch()
  }
}

const retire = (win, id) => {
  windows.delete(id)
  win.id = null
}

const dispatch = (win, id, batch) => {
  for (const event of batch) {
    if (event.type === 'closed') retire(win, id)
    if (event.type === 'click') {
      const handler = win.handlers.get(event.id)
      if (typeof handler === 'function') handler()
    }
    if (event.type === 'key' && typeof win.key_handler === 'function') win.key_handler(event)
  }
}

export const flushGpui = () => {
  for (const [id, win] of windows) {
    const batch = decode_batch(op(OPS.EVENTS, id))
    if (!batch.length) continue
    win.events.value = batch
    dispatch(win, id, batch)
  }
}

globalThis.__flushGpui = flushGpui
const previous = globalThis.__flushUi
globalThis.__flushUi = () => {
  previous?.()
  flushGpui()
}
