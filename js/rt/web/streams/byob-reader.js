// `ReadableStreamBYOBReader` and its `ReadableStreamBYOBRequest`. The reader is
// vended only by readable byte streams (`getReader({ mode: "byob" })` throws a
// `TypeError` otherwise, per spec). Installed at boot by `engine/boot.rs`.
function installByteStreamReader(globalThis) {
  const { streamLocked, genericReaderRelease, readerCancel, makeClosed } = globalThis.__streams

  class ReadableStreamBYOBRequest {
    constructor(controller, view) {
      this._controller = controller
      this._view = view
    }

    get view() {
      return this._view
    }

    respond(bytesWritten) {
      if (this._controller === undefined) throw new TypeError('The BYOB request has already been responded to')
      this._controller._respond(bytesWritten)
    }

    respondWithNewView(view) {
      if (this._controller === undefined) throw new TypeError('The BYOB request has already been responded to')
      this._controller._respondWithNewView(view)
    }
  }

  const releaseBYOBReader = (reader) => {
    genericReaderRelease(reader)
    const error = new TypeError('Reader was released')
    const requests = reader._readIntoRequests
    reader._readIntoRequests = []
    for (const request of requests) request.error(error)
  }

  class ReadableStreamBYOBReader {
    constructor(stream) {
      if (streamLocked(stream)) throw new TypeError('ReadableStream is locked to another reader')
      if (!stream._isByte) throw new TypeError('Cannot get a BYOB reader for a non-byte stream')
      this._kind = 'byob'
      this._stream = stream
      this._readIntoRequests = []
      this._closed = makeClosed()
      stream._reader = this
    }

    get closed() {
      return this._closed.promise
    }

    read(view, options = {}) {
      const min = options.min === undefined ? 1 : options.min
      if (!ArrayBuffer.isView(view)) return Promise.reject(new TypeError('view must be an ArrayBufferView'))
      if (view.byteLength === 0) return Promise.reject(new TypeError('view must not be zero-length'))
      if (min === 0) return Promise.reject(new TypeError('min must be greater than zero'))
      const elements = view instanceof DataView ? view.byteLength : view.length
      if (min > elements) return Promise.reject(new RangeError('min must not exceed the view'))
      if (this._stream === undefined) return Promise.reject(new TypeError('Reader has no stream'))
      const stream = this._stream
      const { promise, resolve, reject } = Promise.withResolvers()
      const request = {
        chunk: (chunk) => resolve({ value: chunk, done: false }),
        close: (chunk) => resolve({ value: chunk, done: true }),
        error: (error) => reject(error),
      }
      stream._disturbed = true
      if (stream._state === 'errored') request.error(stream._storedError)
      else stream._controller._pullInto(view, min, request)
      return promise
    }

    cancel(reason) {
      return readerCancel(this, reason)
    }

    releaseLock() {
      if (this._stream === undefined) return
      releaseBYOBReader(this)
    }

    [Symbol.asyncIterator]() {
      return this
    }
  }

  globalThis.__streams.ReadableStreamBYOBRequest = ReadableStreamBYOBRequest
  globalThis.__streams.ReadableStreamBYOBReader = ReadableStreamBYOBReader
}
installByteStreamReader(globalThis)
