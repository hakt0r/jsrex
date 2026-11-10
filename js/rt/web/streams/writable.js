// `WritableStream`: the default controller, the default writer and the stream.
// Writes are delivered to the sink one at a time; `desiredSize` drives
// backpressure and `writer.ready`/`writer.closed` surface it. A sink write
// rejection errors the stream: the failing `writer.write` and every queued write
// reject, `writer.closed` rejects, and `writer.ready` rejects.
// Installed at boot by `engine/boot.rs`.
function installWritableStream(globalThis) {
  const {
    noop,
    isNonNegativeNumber,
    extractHighWaterMark,
    extractSizeAlgorithm,
    writableLocked,
    makeClosed,
  } = globalThis.__streams

  const makeReady = () => {
    const { promise, resolve, reject } = Promise.withResolvers()
    promise.catch(noop)
    return {
      promise,
      resolve: () => resolve(undefined),
      reject: (error) => reject(error),
      release: () => reject(new TypeError('Writer was released')),
    }
  }

  class WritableStreamDefaultController {
    constructor(stream, sink, strategy) {
      this._stream = stream
      this._hwm = extractHighWaterMark(strategy, 1)
      this._sizeAlgorithm = extractSizeAlgorithm(strategy)
      this._queue = []
      this._queueTotalSize = 0
      this._started = false
      this._writing = false
      this._abortController = new AbortController()
      this._writeAlgorithm = typeof sink.write === 'function' ? (chunk) => sink.write(chunk, this) : () => undefined
      this._closeAlgorithm = typeof sink.close === 'function' ? () => sink.close() : () => undefined
      this._abortAlgorithm = typeof sink.abort === 'function' ? (reason) => sink.abort(reason) : () => undefined
      this._runStart(sink.start)
    }

    get desiredSize() {
      const state = this._stream._state
      if (state === 'errored' || state === 'erroring') return null
      if (state === 'closed') return 0
      return this._hwm - this._queueTotalSize
    }

    get signal() {
      return this._abortController.signal
    }

    error(error) {
      if (this._stream._state !== 'writable') return
      this._errorInternal(error)
    }

    _write(chunk) {
      const stream = this._stream
      if (stream._state === 'errored') return Promise.reject(stream._storedError)
      if (stream._state !== 'writable') return Promise.reject(new TypeError('The stream is not writable'))
      const size = this._sizeAlgorithm(chunk)
      if (!isNonNegativeNumber(size) || size === Infinity) return Promise.reject(new RangeError('Invalid chunk size'))
      const { promise, resolve, reject } = Promise.withResolvers()
      this._queue.push({ chunk, size, resolve, reject })
      this._queueTotalSize += size
      this._updateBackpressure()
      this._advance()
      return promise
    }

    _close() {
      const stream = this._stream
      if (stream._state !== 'writable') return Promise.reject(new TypeError('The stream is not writable'))
      const { promise, resolve, reject } = Promise.withResolvers()
      stream._closeRequest = { resolve, reject }
      this._queue.push({ close: true, size: 0 })
      if (stream._backpressure) {
        stream._backpressure = false
        if (stream._writer) stream._writer._resolveReady()
      }
      this._advance()
      return promise
    }

    _abort(reason) {
      const stream = this._stream
      if (stream._state === 'closed' || stream._state === 'errored') return Promise.resolve(undefined)
      stream._state = 'errored'
      stream._storedError = reason
      this._abortController.abort(reason)
      this._rejectQueue(reason)
      this._rejectClose(reason)
      this._rejectWriter(reason)
      return Promise.resolve(this._abortAlgorithm(reason)).then(noop, (error) => Promise.reject(error))
    }

    _runStart(startAlgorithm) {
      if (typeof startAlgorithm !== 'function') {
        this._started = true
        this._advance()
        return
      }
      Promise.resolve(startAlgorithm(this)).then(
        () => {
          this._started = true
          this._advance()
        },
        (error) => {
          this._started = true
          this._errorInternal(error)
        },
      )
    }

    _advance() {
      const stream = this._stream
      if (!this._started || this._writing) return
      if (stream._state !== 'writable') return
      const entry = this._queue[0]
      if (entry === undefined) return
      if (entry.close) {
        this._processClose()
        return
      }
      this._writing = true
      Promise.resolve(this._writeAlgorithm(entry.chunk)).then(
        () => {
          this._writing = false
          this._queue.shift()
          this._queueTotalSize -= entry.size
          entry.resolve()
          this._updateBackpressure()
          this._advance()
        },
        (error) => {
          this._writing = false
          this._errorInternal(error)
        },
      )
    }

    _processClose() {
      this._writing = true
      Promise.resolve(this._closeAlgorithm()).then(
        () => {
          this._writing = false
          this._queue.shift()
          this._finishClose()
        },
        (error) => {
          this._writing = false
          this._errorInternal(error)
        },
      )
    }

    _finishClose() {
      const stream = this._stream
      stream._state = 'closed'
      const request = stream._closeRequest
      stream._closeRequest = undefined
      if (request) request.resolve(undefined)
      if (stream._writer) stream._writer._closed.resolve()
      this._updateBackpressure()
    }

    _errorInternal(error) {
      const stream = this._stream
      if (stream._state === 'errored' || stream._state === 'closed') return
      stream._state = 'errored'
      stream._storedError = error
      this._abortController.abort(error)
      this._rejectQueue(error)
      this._rejectClose(error)
      this._rejectWriter(error)
    }

    _rejectQueue(error) {
      const pending = this._queue
      this._queue = []
      this._queueTotalSize = 0
      for (const entry of pending) if (entry.reject) entry.reject(error)
    }

    _rejectClose(error) {
      const request = this._stream._closeRequest
      if (request === undefined) return
      this._stream._closeRequest = undefined
      request.reject(error)
    }

    _rejectWriter(error) {
      const writer = this._stream._writer
      if (writer === undefined) return
      writer._closed.reject(error)
      writer._ready.reject(error)
    }

    _updateBackpressure() {
      const stream = this._stream
      if (stream._state !== 'writable') return
      const writer = stream._writer
      if (writer === undefined) return
      const desiredSize = this.desiredSize
      const backpressure = desiredSize !== null && desiredSize <= 0
      if (backpressure === stream._backpressure) return
      stream._backpressure = backpressure
      if (backpressure) writer._resetReady()
      else writer._resolveReady()
    }
  }

  class WritableStreamDefaultWriter {
    constructor(stream) {
      if (writableLocked(stream)) throw new TypeError('WritableStream is locked to another writer')
      this._stream = stream
      this._closed = makeClosed()
      this._ready = makeReady()
      stream._writer = this
      this._refreshReady()
    }

    get closed() {
      return this._closed.promise
    }

    get ready() {
      return this._ready.promise
    }

    get desiredSize() {
      if (this._stream === undefined) throw new TypeError('Writer has no stream')
      return this._stream._controller.desiredSize
    }

    write(chunk) {
      if (this._stream === undefined) return Promise.reject(new TypeError('Writer has no stream'))
      return this._stream._controller._write(chunk)
    }

    close() {
      if (this._stream === undefined) return Promise.reject(new TypeError('Writer has no stream'))
      return this._stream._controller._close()
    }

    abort(reason) {
      if (this._stream === undefined) return Promise.reject(new TypeError('Writer has no stream'))
      return this._stream._controller._abort(reason)
    }

    releaseLock() {
      if (this._stream === undefined) return
      const stream = this._stream
      this._closed.release()
      this._ready.release()
      stream._writer = undefined
      this._stream = undefined
    }

    _refreshReady() {
      const desiredSize = this._stream._controller.desiredSize
      if (desiredSize !== null && desiredSize > 0) this._ready.resolve()
    }

    _resetReady() {
      this._ready = makeReady()
    }

    _resolveReady() {
      this._ready.resolve()
    }
  }

  class WritableStream {
    constructor(sink = {}, strategy = {}) {
      this._state = 'writable'
      this._storedError = undefined
      this._writer = undefined
      this._backpressure = false
      this._closeRequest = undefined
      const underlyingSink = sink === null || sink === undefined ? {} : sink
      if (underlyingSink.type !== undefined) throw new RangeError('The type option is reserved')
      const queuingStrategy = strategy === null || strategy === undefined ? {} : strategy
      this._controller = new WritableStreamDefaultController(this, underlyingSink, queuingStrategy)
    }

    get locked() {
      return writableLocked(this)
    }

    getWriter() {
      return new WritableStreamDefaultWriter(this)
    }

    close() {
      if (writableLocked(this)) return Promise.reject(new TypeError('Cannot close a locked stream'))
      return this._controller._close()
    }

    abort(reason) {
      if (writableLocked(this)) return Promise.reject(new TypeError('Cannot abort a locked stream'))
      return this._controller._abort(reason)
    }
  }

  globalThis.__streams.WritableStreamDefaultController = WritableStreamDefaultController
  globalThis.__streams.WritableStreamDefaultWriter = WritableStreamDefaultWriter
  globalThis.__streams.WritableStream = WritableStream
  globalThis.__streams.writableAbort = (stream, reason) => stream._controller._abort(reason)
  globalThis.__streams.writableClose = (stream) => stream._controller._close()
  globalThis.WritableStream = WritableStream
  globalThis.WritableStreamDefaultWriter = WritableStreamDefaultWriter
}
installWritableStream(globalThis)
