// Channel messaging and broadcast channels, installed at boot by
// `engine/boot.rs`. Inlined after `events.js` (for `EventTarget`) and after
// `web.js` (for `structuredClone`). Defines `MessageEvent`, `MessageChannel`,
// `MessagePort` and `BroadcastChannel`.
//
// `BroadcastChannel` fans out within this runtime and — when the rt-workers
// extension is present — across every other worker runtime in the process, over
// the named bus (`op_worker_broadcast_*`). The bus never delivers to the sender,
// so "never the sender" holds within and across runtimes. `MessagePort` transfer
// is a same-isolate move: the peer and unread queue pass to a fresh port and the
// source closes.
function installMessageGlobals(globalThis) {
  const ENTANGLE = Symbol('MessagePort entanglement')
  const broadcastChannels = new Set()
  const busOps = globalThis.Deno?.core?.ops
  const hasBroadcastBus = Boolean(busOps && typeof busOps.op_worker_broadcast_post === 'function')

  const callOp = (name, ...args) => globalThis.core.op(name, ...args)

  const asTransferList = (transfer) =>
    Array.isArray(transfer) ? transfer : (transfer?.transfer ?? [])

  const cloneForPort = (message, transfer) =>
    globalThis.structuredClone(message, { transfer: asTransferList(transfer) })

  // The cross-runtime half of `BroadcastChannel`. A runtime joins the process
  // bus on its first open channel and leaves on its last close; while joined it
  // polls its inbox each tick and dispatches arrivals to local channels. The
  // poll is a `setTimeout(0)` chain, so it needs no native wake path and stops
  // as soon as every channel closes.
  const broadcastBus = {
    active: false,
    open() {
      if (!hasBroadcastBus || this.active) return
      this.active = true
      callOp('op_worker_broadcast_join')
      this.poll()
    },
    close() {
      if (!this.active) return
      this.active = false
      callOp('op_worker_broadcast_leave')
    },
    poll() {
      if (!this.active) return
      for (const [name, data] of callOp('op_worker_broadcast_take')) BroadcastChannel.dispatch(name, data)
      globalThis.setTimeout(() => this.poll(), 0)
    },
  }

  class MessageEvent extends globalThis.Event {
    constructor(type, init = {}) {
      if (arguments.length === 0) throw new TypeError("Failed to construct 'MessageEvent': 1 argument required, but only 0 present.")
      super(type, init)
      const dict = init ?? {}
      this._data = dict.data === undefined ? null : dict.data
      this._origin = String(dict.origin ?? '')
      this._lastEventId = String(dict.lastEventId ?? '')
      this._source = dict.source ?? null
      this._ports = Object.freeze([...(dict.ports ?? [])])
    }

    get data() {
      return this._data
    }

    get origin() {
      return this._origin
    }

    get lastEventId() {
      return this._lastEventId
    }

    get source() {
      return this._source
    }

    get ports() {
      return this._ports
    }

    get [Symbol.toStringTag]() {
      return 'MessageEvent'
    }
  }

  class MessagePort extends globalThis.EventTarget {
    #peer = null
    #started = false
    #closed = false
    #queue = []
    #scheduled = false
    #onmessage = null
    #onmessageerror = null

    constructor(token) {
      super()
      if (token !== ENTANGLE) throw new TypeError('Illegal constructor')
    }

    // Writes to a closed or disentangled port are dropped, but only after the
    // message is cloned — a non-cloneable value still raises DataCloneError.
    postMessage(message, transfer) {
      const data = cloneForPort(message, transfer)
      if (this.#closed || this.#peer === null || this.#peer.#closed) return
      this.#peer.#enqueue(data)
    }

    start() {
      if (this.#started) return
      this.#started = true
      this.#schedule()
    }

    close() {
      if (this.#closed) return
      this.#closed = true
      this.#queue.length = 0
      if (this.#peer !== null) {
        this.#peer.#peer = null
        this.#peer = null
      }
    }

    get onmessage() {
      return this.#onmessage
    }

    set onmessage(handler) {
      this.#setHandler('message', handler)
    }

    get onmessageerror() {
      return this.#onmessageerror
    }

    set onmessageerror(handler) {
      this.#setHandler('messageerror', handler)
    }

    _entangle(peer) {
      this.#peer = peer
      peer.#peer = this
    }

    _canTransfer() {
      return !this.#closed
    }

    _prepareTransfer() {
      const moved = new MessagePort(ENTANGLE)
      moved.#started = this.#started
      return { clone: moved, commit: () => this._commitTransfer(moved) }
    }

    _commitTransfer(moved) {
      const peer = this.#peer
      const queued = this.#queue
      this.#closed = true
      this.#queue = []
      this.#peer = null
      moved.#queue = queued
      if (peer === null) return
      moved.#peer = peer
      peer.#peer = moved
      moved.#schedule()
    }

    #setHandler(type, handler) {
      const current = type === 'message' ? this.#onmessage : this.#onmessageerror
      if (current !== null) this.removeEventListener(type, current)
      const next = typeof handler === 'function' ? handler : null
      if (type === 'message') this.#onmessage = next
      else this.#onmessageerror = next
      if (next === null) return
      this.addEventListener(type, next)
      if (type === 'message') this.start()
    }

    #enqueue(data) {
      this.#queue.push(data)
      this.#schedule()
    }

    #schedule() {
      if (this.#scheduled || !this.#started || this.#closed || this.#queue.length === 0) return
      this.#scheduled = true
      globalThis.setTimeout(() => this.#flush(), 0)
    }

    #flush() {
      this.#scheduled = false
      if (this.#closed) return
      const pending = this.#queue
      this.#queue = []
      for (const data of pending) this.dispatchEvent(new MessageEvent('message', { data }))
      this.#schedule()
    }
  }

  class MessageChannel {
    constructor() {
      const port1 = new MessagePort(ENTANGLE)
      const port2 = new MessagePort(ENTANGLE)
      port1._entangle(port2)
      this.port1 = port1
      this.port2 = port2
    }
  }

  class BroadcastChannel extends globalThis.EventTarget {
    #name
    #closed = false
    #onmessage = null
    #onmessageerror = null

    constructor(name) {
      super()
      this.#name = String(name)
      if (broadcastChannels.size === 0) broadcastBus.open()
      broadcastChannels.add(this)
    }

    get name() {
      return this.#name
    }

    postMessage(message) {
      if (this.#closed) {
        throw new globalThis.DOMException("Failed to execute 'postMessage' on 'BroadcastChannel': The channel is closed.", 'InvalidStateError')
      }
      const snapshot = globalThis.structuredClone(message)
      const destinations = [...broadcastChannels].filter((channel) => channel !== this && channel.#name === this.#name)
      for (const destination of destinations) globalThis.setTimeout(() => destination.#deliver(snapshot), 0)
      if (hasBroadcastBus) callOp('op_worker_broadcast_post', this.#name, snapshot)
    }

    close() {
      if (this.#closed) return
      this.#closed = true
      broadcastChannels.delete(this)
      if (broadcastChannels.size === 0) broadcastBus.close()
    }

    get onmessage() {
      return this.#onmessage
    }

    set onmessage(handler) {
      this.#setHandler('message', handler)
    }

    get onmessageerror() {
      return this.#onmessageerror
    }

    set onmessageerror(handler) {
      this.#setHandler('messageerror', handler)
    }

    #setHandler(type, handler) {
      const current = type === 'message' ? this.#onmessage : this.#onmessageerror
      if (current !== null) this.removeEventListener(type, current)
      const next = typeof handler === 'function' ? handler : null
      if (type === 'message') this.#onmessage = next
      else this.#onmessageerror = next
      if (next !== null) this.addEventListener(type, next)
    }

    // Deliver a message that arrived from another runtime over the bus to every
    // local channel with the same name. The sender is a different runtime, so
    // every local channel is a valid destination.
    static dispatch(name, data) {
      for (const channel of broadcastChannels) {
        if (channel.#name === name) channel.#deliver(data)
      }
    }

    // Each destination deserializes its own copy, so handlers cannot observe
    // each other's mutations.
    #deliver(snapshot) {
      if (this.#closed) return
      this.dispatchEvent(new MessageEvent('message', { data: globalThis.structuredClone(snapshot) }))
    }
  }

  globalThis.__registerTransferable(MessagePort, {
    canTransfer: (port) => port._canTransfer(),
    prepare: (port) => port._prepareTransfer(),
  })
  globalThis.MessageEvent = MessageEvent
  globalThis.MessageChannel = MessageChannel
  globalThis.MessagePort = MessagePort
  globalThis.BroadcastChannel = BroadcastChannel
}
installMessageGlobals(globalThis)
