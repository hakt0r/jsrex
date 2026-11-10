// The misc Web globals installed at boot. `engine/boot.rs` inlines this file
// (with every other `js/rt/web*` fragment) into `BOOTSTRAP_JS`, so it is a plain
// script fragment — not an ESM module — and runs once, before the user's entry
// module. Here: base64 (`atob`/`btoa`), `AbortController`/`AbortSignal` and
// `performance`. `structuredClone` lives in `web/clone.js`; `crypto`, `URL`,
// `Blob` and `DOMException` live in their own `web/` fragments.
function installWebGlobals(globalThis) {
  const ops = Deno.core.ops

  const B64_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
  const B64URL_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_'
  const B64_LOOKUP = buildBase64Lookup()

  const btoa = (input) => {
    const text = String(input)
    let out = ''
    for (let i = 0; i < text.length; i += 3) {
      const b0 = text.charCodeAt(i)
      const b1 = text.charCodeAt(i + 1)
      const b2 = text.charCodeAt(i + 2)
      if (b0 > 0xff || b1 > 0xff || b2 > 0xff) {
        throw new DOMException('The string contains characters outside of the Latin1 range', 'InvalidCharacterError')
      }
      const n = (b0 << 16) | ((b1 || 0) << 8) | (b2 || 0)
      out += B64_ALPHABET[(n >> 18) & 63]
      out += B64_ALPHABET[(n >> 12) & 63]
      out += Number.isNaN(b1) ? '=' : B64_ALPHABET[(n >> 6) & 63]
      out += Number.isNaN(b2) ? '=' : B64_ALPHABET[n & 63]
    }
    return out
  }

  const atob = (input) => {
    const text = String(input).replace(/[\t\n\f\r ]/g, '')
    if (text.length % 4 === 1) throw new DOMException('The string is not correctly encoded', 'InvalidCharacterError')
    let out = ''
    let buffer = 0
    let bits = 0
    for (let i = 0; i < text.length; i++) {
      const code = text.charCodeAt(i)
      if (code === 0x3d) break
      const value = code < 256 ? B64_LOOKUP[code] : -1
      if (value < 0) throw new DOMException('The string contains invalid characters', 'InvalidCharacterError')
      buffer = (buffer << 6) | value
      bits += 6
      if (bits >= 8) {
        bits -= 8
        out += String.fromCharCode((buffer >> bits) & 0xff)
      }
    }
    return out
  }

  const b64urlEncode = (bytes) => {
    let out = ''
    for (let i = 0; i < bytes.length; i += 3) {
      const low = bytes[i + 1]
      const high = bytes[i + 2]
      const n = (bytes[i] << 16) | ((low ?? 0) << 8) | (high ?? 0)
      out += B64URL_ALPHABET[(n >> 18) & 63] + B64URL_ALPHABET[(n >> 12) & 63]
      if (low === undefined) break
      out += B64URL_ALPHABET[(n >> 6) & 63]
      if (high === undefined) break
      out += B64URL_ALPHABET[n & 63]
    }
    return out
  }

  const b64urlDecode = (text) => {
    const normalized = String(text).replace(/-/g, '+').replace(/_/g, '/')
    const binary = atob(normalized + '='.repeat((4 - (normalized.length % 4)) % 4))
    const out = new Uint8Array(binary.length)
    for (let i = 0; i < binary.length; i++) out[i] = binary.charCodeAt(i)
    return out
  }

  function buildBase64Lookup() {
    const table = new Int16Array(256).fill(-1)
    for (let i = 0; i < B64_ALPHABET.length; i++) table[B64_ALPHABET.charCodeAt(i)] = i
    return table
  }

  class AbortSignal extends globalThis.EventTarget {
    constructor() {
      super()
      this.aborted = false
      this.reason = undefined
      this.onabort = null
    }

    throwIfAborted() {
      if (this.aborted) throw this.reason
    }

    _abort(reason) {
      if (this.aborted) return
      this.aborted = true
      this.reason = reason === undefined ? new DOMException('This operation was aborted', 'AbortError') : reason
      const event = new globalThis.Event('abort')
      this.dispatchEvent(event)
      if (typeof this.onabort === 'function') this.onabort.call(this, event)
    }
  }

  AbortSignal.abort = (reason) => {
    const signal = new AbortSignal()
    signal.aborted = true
    signal.reason = reason === undefined ? new DOMException('This operation was aborted', 'AbortError') : reason
    return signal
  }

  AbortSignal.timeout = (milliseconds) => {
    const ms = Number(milliseconds)
    if (!Number.isFinite(ms) || ms < 0 || ms > 9007199254740991) {
      throw new RangeError('AbortSignal.timeout: milliseconds must be a finite, non-negative number')
    }
    const signal = new AbortSignal()
    setTimeout(
      () => signal._abort(new DOMException('The operation was aborted due to timeout', 'TimeoutError')),
      ms,
    )
    return signal
  }

  AbortSignal.any = (signals) => {
    const sources = [...signals]
    const signal = new AbortSignal()
    const aborted = sources.find((source) => source.aborted)
    if (aborted) {
      signal.aborted = true
      signal.reason = aborted.reason
      return signal
    }
    for (const source of sources) source.addEventListener('abort', () => signal._abort(source.reason), { once: true })
    return signal
  }

  class AbortController {
    constructor() {
      this.signal = new AbortSignal()
    }

    abort(reason) {
      this.signal._abort(reason)
    }
  }

  const now = () => ops.op_timer_now()
  const marks = new Map()
  const measures = []
  const entryObservers = new Set()

  const report = (entry) => {
    for (const observer of entryObservers) observer(entry)
  }

  const resolveTime = (value) => {
    if (marks.has(String(value))) return marks.get(String(value))
    const number = Number(value)
    return Number.isNaN(number) ? 0 : number
  }

  const mark = (name) => {
    const startTime = now()
    marks.set(String(name), startTime)
    report({ name: String(name), entryType: 'mark', startTime, duration: 0 })
  }

  const measure = (name, start, end) => {
    const startTime = start === undefined ? 0 : resolveTime(start)
    const endTime = end === undefined ? now() : resolveTime(end)
    const entry = { name: String(name), entryType: 'measure', startTime, duration: endTime - startTime }
    measures.push(entry)
    report(entry)
  }

  const getEntries = () => [
    ...[...marks].map(([name, startTime]) => ({ name, entryType: 'mark', startTime, duration: 0 })),
    ...measures,
  ]

  globalThis.AbortSignal = AbortSignal
  globalThis.AbortController = AbortController
  globalThis.self = globalThis
  globalThis.reportError = (error) => {
    queueMicrotask(() => {
      throw error
    })
  }
  globalThis.atob = atob
  globalThis.btoa = btoa
  globalThis.__b64url = { encode: b64urlEncode, decode: b64urlDecode }
  class TextEncoderStream {
    constructor() {
      const encoder = new TextEncoder()
      this._transform = new TransformStream({ transform: (chunk, controller) => controller.enqueue(encoder.encode(chunk)) })
      this.readable = this._transform.readable
      this.writable = this._transform.writable
    }

    get encoding() {
      return 'utf-8'
    }
  }

  class TextDecoderStream {
    constructor(label = 'utf-8', options = {}) {
      const decoder = new TextDecoder(label, options)
      this._transform = new TransformStream({
        transform: (chunk, controller) => controller.enqueue(decoder.decode(chunk, { stream: true })),
      })
      this.readable = this._transform.readable
      this.writable = this._transform.writable
      this.encoding = decoder.encoding
      this.fatal = Boolean(options.fatal)
      this.ignoreBOM = Boolean(options.ignoreBOM)
    }
  }

  const nav = ops.op_web_navigator()
  globalThis.navigator = {
    hardwareConcurrency: ops.op_web_hardware_concurrency(),
    userAgent: 'jsrex',
    language: nav.language,
    languages: nav.languages,
    platform: nav.platform,
    onLine: true,
  }
  globalThis.TextEncoderStream = TextEncoderStream
  globalThis.TextDecoderStream = TextDecoderStream

  // The seam `PerformanceObserver` (its own fragment) registers with: it gets a
  // callback per entry and a function that unregisters it.
  globalThis.__perfObserve = (observer) => {
    entryObservers.add(observer)
    return () => entryObservers.delete(observer)
  }

  globalThis.performance = {
    now,
    timeOrigin: Date.now() - now(),
    mark,
    measure,
    getEntries,
    getEntriesByName: (name) => getEntries().filter((entry) => entry.name === name),
    clearMarks: (name) => (name === undefined ? marks.clear() : marks.delete(String(name))),
    clearMeasures: (name) => {
      const keep = name === undefined ? [] : measures.filter((entry) => entry.name !== String(name))
      measures.length = 0
      measures.push(...keep)
    },
    toJSON() {
      return { timeOrigin: this.timeOrigin }
    },
  }
}
installWebGlobals(globalThis)
