// rt:net Request — the request surface plus its lazy head parsing.

import { OPS, native } from './bridge.js'
import { decodeUtf8 } from './utf8.js'
import { bodyToBytes, isStreamBody, ownRequestBodyBytes, readAllBody, requestAllBytes, requestBodyStream, withAsyncIterator } from './body.js'
import { parseFormData } from './form.js'
import { Headers } from './headers.js'
import { parseHead, headersFromBlob } from './head.js'
import { file } from './file.js'
import { Response } from './response.js'

const FORWARD_ID = 'op_net_request_forward_id'
const FORWARD_CANCEL = 'op_net_request_forward_cancel'

const noop = () => {}

const throw_if_aborted = (signal) => {
  if (signal?.aborted) throw signal.reason
}

const abort_reason = (signal) => (error) => {
  if (signal?.aborted) throw signal.reason
  throw error
}

/** An HTTP request. `target` may be an absolute URL or an origin-form path. */
export class Request {
  #method
  #url
  #redirect = 'follow'
  #headers = null
  #headerBlob = null
  #trailers = null
  #trailersBlob = null
  #body
  /** A caller-supplied stream body, forwarded without buffering. */
  #inputStream = null
  /** A native single-use id when the body is streamed (rt:http or rt:net). */
  #bodyStreamId = null
  #bodyStreamKind = 'http'
  #bodyStream = null
  #bodyUsed = false
  /** Fast path: the raw request head, parsed lazily. */
  #hasRawHead = false
  #rawView = null
  #rawOff = 0
  #rawLen = 0
  #parsed = null
  /** Connection id + the client's keep-alive wish, carried back to `submit`. */
  #conn = 0
  #clientKeepAlive = true
  /** The server id this request arrived on, for the WebSocket upgrade seam. */
  #serverId = 0
  /** The server entry this request arrived on (its `ops`/`sockets`, upgrade seam). */
  #server = null

  constructor(input, init = {}) {
    let method = 'GET'
    let headers = null
    let headerBlob = null
    let body = null
    let inputStream = null
    let redirect = 'follow'
    let url

    if (input instanceof Request) {
      url = input.#url
      method = input.#method
      redirect = input.#redirect
      // Carry whichever form the source request holds, so a clone does not
      // force header materialization the original never needed.
      if (input.#headers !== null) headers = new Headers(input.#headers)
      else headerBlob = input.#headerBlob
      body = input.#body
      inputStream = input.#inputStream
    } else {
      url = String(input)
    }

    if (init.method != null) method = String(init.method).toUpperCase()
    if (init.headers != null) headers = new Headers(init.headers)
    if (init.body != null) {
      inputStream = isStreamBody(init.body) ? init.body : null
      body = inputStream === null ? bodyToBytes(init.body) : null
    }
    if (init.redirect != null) redirect = redirectMode(init.redirect)

    this.#method = method
    this.#url = url
    this.#redirect = redirect
    this.#headers = headers
    this.#headerBlob = headerBlob
    this.#body = body
    this.#inputStream = inputStream
  }

  /**
   * Fast path for `__dispatch`: the native side hands the request metadata as a
   * packed header blob, so the `Headers` map (and its per-header checks) is
   * built lazily, on first access. A handler that never reads
   * `request.headers` — the common hello-world case — pays nothing for them.
   */
  static fromNative(url, method, headerBlob, body, conn, serverId, server = null, trailers = '', bodyStream = null, bodyStreamKind = 'http') {
    const request = new Request(url)
    request.#method = method
    request.#headers = null
    request.#headerBlob = headerBlob ?? null
    request.#trailersBlob = trailers ?? null
    request.#body = body ?? null
    request.#bodyStreamId = bodyStream ?? null
    request.#bodyStreamKind = bodyStreamKind
    request.#conn = conn ?? 0
    request.#serverId = serverId ?? 0
    request.#server = server
    return request
  }

  /**
   * The compact-path constructor: the request is a raw head slice into the
   * tick's blob. `method`/`url`/`headers` are parsed on first access; a handler
   * that never reads the request pays nothing.
   */
  static fromRawHead(conn, clientKeepAlive, rawView, rawOff, rawLen, body, serverId, server = null, bodyStream = null, kind = 'net') {
    const request = new Request('/')
    request.#conn = conn
    request.#clientKeepAlive = clientKeepAlive
    request.#serverId = serverId ?? 0
    request.#server = server
    request.#hasRawHead = true
    request.#rawView = rawView
    request.#rawOff = rawOff
    request.#rawLen = rawLen
    request.#body = body ?? null
    request.#bodyStreamId = bodyStream ?? null
    request.#bodyStreamKind = kind
    request.#headers = null
    request.#headerBlob = null
    return request
  }

  _parsedHead() {
    let parsed = this.#parsed
    if (parsed === null) {
      parsed = parseHead(this.#rawView, this.#rawOff, this.#rawLen)
      this.#parsed = parsed
    }
    return parsed
  }

  /** The connection id this request arrived on (native bridge use). */
  _conn() {
    return this.#conn
  }

  /** The client's keep-alive wish (native bridge use). */
  _clientKeepAlive() {
    return this.#clientKeepAlive
  }

  get method() {
    return this.#hasRawHead ? this._parsedHead().method : this.#method
  }

  get url() {
    return this.#hasRawHead ? this._parsedHead().url : this.#url
  }

  get redirect() {
    return this.#redirect
  }

  /**
   * The connection this request arrived on. Pass it to
   * `server.passConnection(request.connId, channel)` to hand the live socket to a
   * worker.
   */
  get connId() {
    return this.#conn
  }

  /** The server id this request arrived on (the WebSocket upgrade seam). */
  get serverId() {
    return this.#serverId
  }

  /** The server entry this request arrived on (the WebSocket upgrade seam). */
  _server() {
    return this.#server
  }

  get headers() {
    if (this.#hasRawHead) {
      return this._parsedHead().headers
    }
    let headers = this.#headers
    if (headers === null) {
      headers = headersFromBlob(this.#headerBlob)
      this.#headers = headers
      this.#headerBlob = null
    }
    return headers
  }

  get trailers() {
    let trailers = this.#trailers
    if (trailers === null) {
      trailers = headersFromBlob(this.#trailersBlob)
      this.#trailers = trailers
      this.#trailersBlob = null
    }
    return trailers
  }

  /** The request body bytes, or `null`. A streamed body must be consumed with
   * `body` or `bytes()`; see {@link body}. */
  get bodyBytes() {
    if (this.#bodyStreamId !== null || this.#inputStream !== null) {
      throw new TypeError('rt:http: request.body is streamed; use await request.bytes() or request.body')
    }
    return this.#body
  }

  /** The live body stream, or `null` when the body is buffered (native use). */
  _bodyStream() {
    if (this.#bodyStreamId !== null) return this.#streamBody()
    return this.#inputStream
  }

  /**
   * The request body as a `ReadableStream` of `Uint8Array` chunks, or `null`
   * when there is no body. It is also async-iterable. Reading it marks the body
   * used; a later `bytes()` throws. A buffered body is exposed as one chunk.
   */
  get body() {
    if (this.#bodyStreamId !== null) return this.#streamBody()
    if (this.#inputStream !== null) return withAsyncIterator(this.#inputStream)
    return this.#bufferedBody()
  }

  #streamBody() {
    if (this.#bodyStream === null) {
      this.#bodyStream = requestBodyStream(this.#bodyStreamKind, this.#serverId, this.#bodyStreamId, () => {
        this.#bodyUsed = true
      })
    }
    return this.#bodyStream
  }

  #bufferedBody() {
    if (this.#body === null) return null
    if (this.#bodyStream === null) {
      const body = this.#body
      this.#bodyStream = withAsyncIterator(
        new globalThis.ReadableStream({
          pull: (controller) => {
            this.#bodyUsed = true
            controller.enqueue(body)
            controller.close()
          },
        }),
      )
    }
    return this.#bodyStream
  }

  async text() {
    return decodeUtf8(await this.bytes())
  }

  async json() {
    return JSON.parse(decodeUtf8(await this.bytes()))
  }

  async arrayBuffer() {
    const bytes = await this.bytes()
    if (bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength) return bytes.buffer
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)
  }

  /**
   * The request body as bytes. When the whole body fits the server's body arena
   * the result is a view over that arena: it is valid until the response is
   * submitted (or its `release()` is called), so copy it if the handler needs to
   * keep it. A body too large for a slot is an owned copy, with no such limit.
   */
  async bytes() {
    if (this.#bodyUsed) throw new TypeError('rt:net: request body already consumed')
    if (this.#bodyStreamId !== null) {
      this.#bodyUsed = true
      const all = requestAllBytes(this.#bodyStreamKind, this.#serverId, this.#bodyStreamId)
      if (all !== null) {
        const bytes = await all
        if (bytes === null) throw new TypeError('rt:http: request body was cancelled or the connection closed')
        return bytes
      }
      return readAllBody(this.#streamBody())
    }
    if (this.#inputStream !== null) {
      this.#bodyUsed = true
      return readAllBody(this.#inputStream)
    }
    const body = this.#body
    this.#bodyUsed = true
    if (body) {
      const shared = ownRequestBodyBytes(this.#bodyStreamKind, this.#serverId, this.#conn, body)
      if (shared) return shared
    }
    return new Uint8Array(body ?? new Uint8Array(0))
  }

  async blob() {
    return new globalThis.Blob([await this.bytes()], { type: this.headers.get('content-type') ?? '' })
  }

  async formData() {
    return parseFormData(await this.bytes(), this.headers.get('content-type') ?? '')
  }

  /**
   * Forward this already-parsed request to `channel` and relay the response
   * back. Metadata and body are copied (ADR-0007): a parsed request is never a
   * zero-copy unit. Rejects if the receiver disappears before answering, or
   * with `options.signal.reason` when the signal aborts; aborting also cancels
   * the native forward so a queued body and its reply slot are freed.
   */
  async forward(channel, options = {}) {
    const signal = options?.signal ?? null
    throw_if_aborted(signal)
    const has_body = this.#body !== null || this.#bodyStreamId !== null || this.#inputStream !== null
    const body = has_body ? new Uint8Array(await this.bytes()) : null
    throw_if_aborted(signal)
    const id = native(FORWARD_ID)
    const on_abort = () => Promise.resolve().then(() => native(FORWARD_CANCEL, id)).catch(noop)
    signal?.addEventListener('abort', on_abort, { once: true })
    const unlisten = () => signal?.removeEventListener('abort', on_abort)
    const reply = await native(
      OPS.requestForward,
      id,
      String(channel),
      this.method,
      this.url,
      this.headers.toBlob(),
      this.trailers.toBlob(),
      body,
    ).catch(abort_reason(signal)).finally(unlisten)
    return new Response(reply.bodyFile ? file(reply.bodyFile) : reply.body, {
      status: reply.status,
      headers: headersFromBlob(reply.headers),
    })
  }

  clone() {
    if (this.#bodyStreamId !== null || this.#inputStream !== null) {
      throw new TypeError('rt:http: cannot clone a request with a streamed body')
    }
    return new Request(this)
  }
}

const REDIRECT_MODES = new Set(['follow', 'error', 'manual'])

function redirectMode(value) {
  const mode = String(value)
  if (!REDIRECT_MODES.has(mode)) throw new TypeError(`Request: invalid redirect mode ${JSON.stringify(mode)}`)
  return mode
}
