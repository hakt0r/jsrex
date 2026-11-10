// rt:net Response — the response surface plus the native descriptor shape.

import { coreBridge } from './bridge.js'
import { decodeUtf8 } from './utf8.js'
import { bodyToBytes, isStreamBody, openStream } from './body.js'
import { parseFormData } from './form.js'
import { Headers } from './headers.js'

/** An HTTP response. `body` is a live `ReadableStream`. */
export class Response {
  #status
  #statusText
  #headers
  #url
  #redirected
  #body
  #stream
  #byteStream
  /** A `file()` handle when the body is a zero-copy file. */
  #file = null
  /** Whether `#body` is a native arena view sent in place (zero-copy). */
  #zeroCopy = false
  /** The registered external-arena ref for a zero-copy buffer body. */
  #bodyRef = null
  /** The abort signal that cancels a streaming body, if any. */
  #signal = null
  /** The signal/source this response streams as SSE, if any. */
  sseSource = null
  /** The native cell id that drives the SSE stream, if any. */
  sseCell = null

  constructor(body = null, init = {}) {
    this.#status = init.status ?? 200
    this.#statusText = init.statusText ?? defaultStatusText(this.#status)
    this.#headers = new Headers(init.headers)
    this.#url = init.url ?? ''
    this.#redirected = init.redirected ?? false
    if (isStreamBody(body)) {
      this.#stream = body
      this.#signal = init.signal ?? null
    } else if (body && typeof body === 'object' && body.__jsrexFile === true) {
      this.#file = body
      if (body.type && !this.#headers.has('content-type')) this.#headers.set('content-type', body.type)
    } else {
      this.#body = bodyToBytes(body)
      this.#zeroCopy = init.zeroCopy !== false && isArenaView(this.#body)
    }
  }

  static json(data, init = {}) {
    const headers = new Headers(init.headers)
    if (!headers.has('content-type')) headers.set('content-type', 'application/json; charset=utf-8')
    return new Response(JSON.stringify(data), { ...init, headers })
  }

  static text(data, init = {}) {
    const headers = new Headers(init.headers)
    if (!headers.has('content-type')) headers.set('content-type', 'text/plain; charset=utf-8')
    return new Response(data, { ...init, headers })
  }

  static redirect(url, status = 302) {
    const headers = new Headers({ location: String(url) })
    return new Response(null, { status, headers })
  }

  static error() {
    return new Response(null, { status: 0, statusText: '' })
  }

  get status() {
    return this.#status
  }

  get statusText() {
    return this.#statusText
  }

  get ok() {
    return this.#status >= 200 && this.#status < 300
  }

  get headers() {
    return this.#headers
  }

  get url() {
    return this.#url
  }

  get redirected() {
    return this.#redirected
  }

  /** The file path when the body is a zero-copy `file()` handle, else `null`. */
  get bodyFile() {
    return this.#file ? this.#file.path : null
  }

  /** The body as a `ReadableStream` (a live native stream, or one over bytes). */
  get body() {
    if (this.#stream) return this.#stream
    this.#byteStream ??= bytesToStream(this.#body)
    return this.#byteStream
  }

  /** The encoded response body, or `null`. Used by the native bridge. */
  get bodyBytes() {
    if (this.#stream) throw streamBodyError()
    return this.#body
  }

  /** Whether the body is a live `ReadableStream` (streamed, not buffered). */
  get isStream() {
    return this.#stream != null
  }

  /** The `file()` handle when the body is a file, else `null`. */
  get file() {
    return this.#file
  }

  /** Whether the body is a native arena view to send in place (zero-copy). */
  get isZeroCopy() {
    return this.#zeroCopy
  }

  async text() {
    return decodeUtf8(await this.#readAll())
  }

  async json() {
    return JSON.parse(decodeUtf8(await this.#readAll()))
  }

  async arrayBuffer() {
    return this.#readAll().then(asArrayBuffer)
  }

  async bytes() {
    return this.#readAll()
  }

  async blob() {
    const bytes = await this.#readAll()
    return new globalThis.Blob([bytes], { type: this.#headers.get('content-type') ?? '' })
  }

  async formData() {
    return parseFormData(await this.#readAll(), this.#headers.get('content-type') ?? '')
  }

  /** Consume the body into one `Uint8Array` (releases any arena views). */
  async #readAll() {
    if (!this.#stream) return this.#body ?? new Uint8Array(0)
    return readStream(this.#stream)
  }

  clone() {
    const init = {
      status: this.#status,
      statusText: this.#statusText,
      headers: this.#headers,
      url: this.#url,
      redirected: this.#redirected,
    }
    const copy = this.#stream ? new Response(this.#stream, init) : new Response(this.#body, init)
    copy.sseSource = this.sseSource
    copy.sseCell = this.sseCell
    return copy
  }

  /**
   * The shape rt-core sends back to native for one tick's responses. A stream
   * body registers a single-use native id and is pulled once per tick; it never
   * carries a `content-length`.
   */
  toDescriptor(server = 0, kind = 'net', conn = 0) {
    if (this.#stream) {
      this.#headers.delete('content-length')
      this.#headers.delete('transfer-encoding')
      const stream = openStream(this.#stream, kind, server, conn, this.#signal)
      return {
        status: this.#status,
        headers: this.#headers.toBlob(),
        body: null,
        bodyRef: null,
        bodyFile: null,
        sse: false,
        sseCell: null,
        stream,
      }
    }
    let body = null
    let bodyRef = null
    let bodyFile = null
    if (this.#file) {
      bodyFile = this.#file.path
    } else if (this.#zeroCopy && this.#body) {
      const core = coreBridge()
      if (core && typeof core.op === 'function') {
        this.#bodyRef ??= core.op('op_net_body_register', this.#body)
        bodyRef = this.#bodyRef
        this.#bodyRef = null
      }
    } else {
      body = this.#body
    }
    return {
      status: this.#status,
      headers: this.#headers.toBlob(),
      body,
      bodyRef,
      bodyFile,
      sse: this.sseSource != null,
      sseCell: this.sseCell ?? null,
    }
  }
}

const isArenaView = (body) => body instanceof Uint8Array && typeof body.arena === 'number'

const streamBodyError = () =>
  new TypeError('rt:net: a streaming body is write-only; use toDescriptor() to send it')

function bytesToStream(bytes) {
  return new globalThis.ReadableStream({
    start(controller) {
      if (bytes && bytes.length) controller.enqueue(bytes)
      controller.close()
    },
  })
}

async function readStream(stream) {
  const reader = stream.getReader()
  const parts = []
  let total = 0
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    const copy = new Uint8Array(value)
    if (value && typeof value.release === 'function') value.release()
    parts.push(copy)
    total += copy.length
  }
  const out = new Uint8Array(total)
  let offset = 0
  for (const part of parts) {
    out.set(part, offset)
    offset += part.length
  }
  return out
}

const asArrayBuffer = (bytes) => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)

function defaultStatusText(status) {
  switch (status) {
    case 200: return 'OK'
    case 201: return 'Created'
    case 204: return 'No Content'
    case 301: return 'Moved Permanently'
    case 302: return 'Found'
    case 304: return 'Not Modified'
    case 400: return 'Bad Request'
    case 401: return 'Unauthorized'
    case 403: return 'Forbidden'
    case 404: return 'Not Found'
    case 500: return 'Internal Server Error'
    default: return ''
  }
}
