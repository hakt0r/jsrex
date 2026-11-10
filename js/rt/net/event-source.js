// rt:net EventSource — the SSE *client*.
//
// Read as an async iterable of events (`for await (const event of source)`) or
// through the `event` signal — never `onmessage` (contracts.md §3). Built on
// `fetch`, whose body is now a live `ReadableStream`: frames are parsed and
// yielded as they arrive, so a reconnecting feed is live rather than replayed.

import { fetch } from './fetch.js'
import { signal } from '../signals.js'
import { decodeUtf8 } from './utf8.js'

const CONNECTING = 0
const OPEN = 1
const CLOSED = 2

export class EventSource extends EventTarget {
  constructor(url, init = {}) {
    super()
    this.url = String(url)
    this.withCredentials = Boolean(init.withCredentials)
    this.readyState = CONNECTING
    this.event = signal(null)
    this._init = init
    this._closed = false
    this._reader = null
  }

  /** Stop iterating and release the underlying body stream. */
  close() {
    this._closed = true
    this.readyState = CLOSED
    const reader = this._reader
    this._reader = null
    if (reader) reader.cancel().catch(noop)
  }

  _emit(event) {
    this.event.value = event
    this.dispatchEvent(new CustomEvent(event.type, { detail: event }))
    return event
  }

  async *events() {
    const response = await fetch(this.url, {
      headers: { accept: 'text/event-stream', ...(this._init.headers ?? {}) },
      signal: this._init.signal,
    })
    if (!response.ok) {
      this.readyState = CLOSED
      this.dispatchEvent(new Event('error'))
      throw new DOMException(`EventSource: ${response.status} ${response.statusText}`, 'NetworkError')
    }
    this.readyState = OPEN
    this.dispatchEvent(new Event('open'))
    const reader = response.body.getReader()
    this._reader = reader
    const parser = new EventStreamParser()
    let finished = false
    try {
      for (;;) {
        const { value, done } = await reader.read()
        if (done) {
          finished = true
          break
        }
        if (this._closed) break
        for (const event of parser.push(value)) yield this._emit(event)
      }
    } finally {
      this._reader = null
      if (!finished) await reader.cancel().catch(noop)
    }
    for (const event of parser.flush()) yield this._emit(event)
    this.close()
  }

  [Symbol.asyncIterator]() {
    return this.events()
  }
}

/** An incremental `text/event-stream` parser: frames are emitted as they end. */
class EventStreamParser {
  constructor() {
    this.carry = EMPTY
    this.data = []
    this.type = null
    this.id = ''
    this.retry = null
  }

  push(chunk) {
    const events = []
    const view = chunk ?? EMPTY
    const start = this.consumeCarry(view, events)
    const next = this.consumeLines(view, start, events)
    if (next < view.length) this.carry = copyTail(view, next)
    releaseChunk(chunk)
    return events
  }

  flush() {
    const events = []
    if (this.carry.length > 0) this.consumeLine(this.carry, events)
    this.carry = EMPTY
    const event = this.flushData()
    if (event) events.push(event)
    return events
  }

  consumeCarry(view, events) {
    if (this.carry.length === 0) return 0
    const nl = view.indexOf(10)
    if (nl < 0) {
      this.carry = concat(this.carry, view)
      return view.length
    }
    this.consumeLine(concat(this.carry, view.subarray(0, nl)), events)
    this.carry = EMPTY
    return nl + 1
  }

  consumeLines(view, start, events) {
    let from = start
    for (;;) {
      const nl = view.indexOf(10, from)
      if (nl < 0) return from
      this.consumeLine(view.subarray(from, nl), events)
      from = nl + 1
    }
  }

  consumeLine(bytes, events) {
    const event = this.line(decodeUtf8(stripCr(bytes)))
    if (event) events.push(event)
  }

  line(text) {
    if (text === '') return this.flushData()
    if (text.startsWith(':')) return null
    const colon = text.indexOf(':')
    const field = colon < 0 ? text : text.slice(0, colon)
    const value = colon < 0 ? '' : stripSpace(text.slice(colon + 1))
    if (field === 'data') this.data.push(value)
    else if (field === 'event') this.type = value
    else if (field === 'id') this.id = value
    else if (field === 'retry') this.retry = Number(value)
    return null
  }

  flushData() {
    if (this.data.length === 0) return null
    const event = { type: this.type ?? 'message', data: this.data.join('\n'), lastEventId: this.id, retry: this.retry }
    this.data = []
    this.type = null
    return event
  }
}

const EMPTY = new Uint8Array(0)

function concat(left, right) {
  const out = new Uint8Array(left.length + right.length)
  out.set(left, 0)
  out.set(right, left.length)
  return out
}

// Only an incomplete line crossing a chunk boundary is copied here; every
// complete event payload is decoded to a string (the tick's owned boundary).
const copyTail = (view, from) => view.slice(from)

const releaseChunk = (chunk) => {
  if (chunk && typeof chunk.release === 'function') chunk.release()
}

const stripCr = (line) => (line.length > 0 && line[line.length - 1] === 13 ? line.subarray(0, line.length - 1) : line)
const stripSpace = (value) => (value.startsWith(' ') ? value.slice(1) : value)
const noop = () => {}
