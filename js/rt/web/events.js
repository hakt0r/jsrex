// The DOM event model installed at boot: `EventTarget`, `Event` and
// `CustomEvent` (WHATWG DOM §2). `engine/boot.rs` inlines this file as a plain
// script fragment, and it MUST be concatenated before `js/rt/web.js`: the
// `AbortSignal` there declares `extends EventTarget` when its class is
// evaluated, so the global must already exist.
function installEventGlobals(globalThis) {
  const NONE = 0
  const AT_TARGET = 2

  const listeners = new WeakMap()

  const listenersOf = (target) => {
    let map = listeners.get(target)
    if (map === undefined) {
      map = new Map()
      listeners.set(target, map)
    }
    return map
  }

  const flattened = (options) => {
    if (typeof options === 'boolean') return { capture: options, once: false, passive: false, signal: null }
    if (options == null) return { capture: false, once: false, passive: false, signal: null }
    return {
      capture: Boolean(options.capture),
      once: Boolean(options.once),
      passive: Boolean(options.passive),
      signal: options.signal ?? null,
    }
  }

  const captureOf = (options) => (typeof options === 'boolean' ? options : Boolean(options?.capture))

  const reportListenerError = (error) => {
    if (typeof globalThis.reportError === 'function') return void globalThis.reportError(error)
    queueMicrotask(() => {
      throw error
    })
  }

  const callListener = (listener, event, target) =>
    typeof listener.callback === 'function'
      ? listener.callback.call(target, event)
      : listener.callback.handleEvent.call(listener.callback, event)

  const removeListener = (target, type, listener) => {
    const list = listenersOf(target).get(type)
    if (list === undefined) return
    const index = list.indexOf(listener)
    if (index < 0) return
    listener.removed = true
    list.splice(index, 1)
  }

  // A standalone `EventTarget` is not in a tree, so there is no capture/bubble
  // walk: every listener for the type runs once, in registration order, on the
  // single target (matches Chromium and Node for `new EventTarget()`; the DOM
  // §2.9 two-pass path only reorders listeners on ancestors). A listener may add
  // or remove during dispatch — we iterate a snapshot, remove `once` before it
  // runs, and a listener that throws is reported and skipped so it cannot abort
  // the remaining listeners.
  const invoke = (target, event) => {
    event._currentTarget = target
    const all = listenersOf(target).get(event._type)
    if (all === undefined) return
    for (const listener of all.slice()) {
      if (listener.removed) continue
      if (listener.once) removeListener(target, event._type, listener)
      if (listener.passive) event._passive = true
      try {
        callListener(listener, event, target)
      } catch (error) {
        reportListenerError(error)
      }
      event._passive = false
      if (event._stopImmediate) break
    }
  }

  class Event {
    constructor(type, init = {}) {
      if (arguments.length === 0) throw new TypeError("Failed to construct 'Event': 1 argument required, but only 0 present.")
      const dict = init ?? {}
      this._type = String(type)
      this._bubbles = Boolean(dict.bubbles)
      this._cancelable = Boolean(dict.cancelable)
      this._composed = Boolean(dict.composed)
      this._target = null
      this._currentTarget = null
      this._eventPhase = NONE
      this._stop = false
      this._stopImmediate = false
      this._canceled = false
      this._passive = false
      this._dispatching = false
      this._initialized = true
      this._timeStamp = globalThis.performance ? globalThis.performance.now() : Date.now()
    }

    get type() {
      return this._type
    }

    get bubbles() {
      return this._bubbles
    }

    get cancelable() {
      return this._cancelable
    }

    get composed() {
      return this._composed
    }

    get target() {
      return this._target
    }

    get srcElement() {
      return this._target
    }

    get currentTarget() {
      return this._currentTarget
    }

    get eventPhase() {
      return this._eventPhase
    }

    get defaultPrevented() {
      return this._canceled
    }

    get isTrusted() {
      return false
    }

    get timeStamp() {
      return this._timeStamp
    }

    get cancelBubble() {
      return this._stop
    }

    set cancelBubble(value) {
      if (value) this._stop = true
    }

    get returnValue() {
      return !this._canceled
    }

    set returnValue(value) {
      if (value === false) this.preventDefault()
    }

    get [Symbol.toStringTag]() {
      return 'Event'
    }

    composedPath() {
      return this._dispatching ? [this._target] : []
    }

    stopPropagation() {
      this._stop = true
    }

    stopImmediatePropagation() {
      this._stop = true
      this._stopImmediate = true
    }

    preventDefault() {
      if (this._cancelable && !this._passive) this._canceled = true
    }

    initEvent(type, bubbles = false, cancelable = false) {
      if (this._dispatching) return
      this._type = String(type)
      this._bubbles = Boolean(bubbles)
      this._cancelable = Boolean(cancelable)
      this._target = null
      this._stop = false
      this._stopImmediate = false
      this._canceled = false
      this._initialized = true
    }
  }

  Event.NONE = NONE
  Event.CAPTURING_PHASE = 1
  Event.AT_TARGET = AT_TARGET
  Event.BUBBLING_PHASE = 3
  Event.prototype.NONE = NONE
  Event.prototype.CAPTURING_PHASE = 1
  Event.prototype.AT_TARGET = AT_TARGET
  Event.prototype.BUBBLING_PHASE = 3

  class CustomEvent extends Event {
    constructor(type, init = {}) {
      super(type, init)
      const dict = init ?? {}
      this._detail = 'detail' in dict ? dict.detail : null
    }

    get detail() {
      return this._detail
    }

    get [Symbol.toStringTag]() {
      return 'CustomEvent'
    }

    initCustomEvent(type, bubbles = false, cancelable = false, detail = null) {
      if (this._dispatching) return
      this.initEvent(type, bubbles, cancelable)
      this._detail = detail
    }
  }

  class EventTarget {
    addEventListener(type, callback, options) {
      const { capture, once, passive, signal } = flattened(options)
      if (callback == null) return
      if (typeof callback !== 'function' && typeof callback !== 'object') {
        throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': parameter 2 is not of type 'EventListener'.")
      }
      if (signal && signal.aborted) return
      const key = String(type)
      const all = listenersOf(this).get(key)
      if (all !== undefined && all.some((listener) => listener.callback === callback && listener.capture === capture)) return
      const listener = { callback, capture, once, passive, signal, removed: false }
      listenersOf(this).set(key, all === undefined ? [listener] : all.concat(listener))
      if (signal) signal.addEventListener('abort', () => removeListener(this, key, listener), { once: true })
    }

    removeEventListener(type, callback, options) {
      const capture = captureOf(options)
      const all = listenersOf(this).get(String(type))
      if (all === undefined) return
      const listener = all.find((entry) => entry.callback === callback && entry.capture === capture)
      if (listener) removeListener(this, String(type), listener)
    }

    dispatchEvent(event) {
      if (!(event instanceof Event)) {
        throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.")
      }
      if (event._dispatching || !event._initialized) {
        throw new DOMException('The event is already being dispatched', 'InvalidStateError')
      }
      event._dispatching = true
      event._target = this
      event._eventPhase = AT_TARGET
      invoke(this, event)
      event._eventPhase = NONE
      event._currentTarget = null
      event._dispatching = false
      event._stop = false
      event._stopImmediate = false
      return !event._canceled
    }
  }

  globalThis.EventTarget = EventTarget
  globalThis.Event = Event
  globalThis.CustomEvent = CustomEvent
}
installEventGlobals(globalThis)
