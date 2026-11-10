// The default `ReadableStream`: chunk queue, pull/backpressure, the default
// controller and reader, and the async iterator. The byte (`type: "bytes"`)
// controller, the BYOB reader and the pipe/tee/from surface live in `byob.js` and
// `pipe.js`. Installed at boot by `engine/boot.rs`.
function installReadableStream(globalThis) {
  const {
    noop,
    isNonNegativeNumber,
    extractHighWaterMark,
    extractSizeAlgorithm,
    streamLocked,
    streamClose,
    streamError,
    streamFulfillReadRequest,
    streamCancel,
    genericReaderRelease,
    readerCancel,
    makeClosed,
  } = globalThis.__streams

  const enqueueValue = (controller, chunk, size) => {
    controller._queue.push({ chunk, size })
    controller._queueTotalSize += size
  }

  const dequeueValue = (controller) => {
    const entry = controller._queue.shift()
    controller._queueTotalSize -= entry.size
    if (controller._queueTotalSize < 0) controller._queueTotalSize = 0
    return entry.chunk
  }

  class ReadableStreamDefaultController {
    constructor(stream, source, strategy) {
      this._stream = stream
      this._hwm = extractHighWaterMark(strategy, 1)
      this._sizeAlgorithm = extractSizeAlgorithm(strategy)
      this._queue = []
      this._queueTotalSize = 0
      this._closeRequested = false
      this._started = false
      this._pulling = false
      this._pullAgain = false
      this._pullAlgorithm = typeof source.pull === 'function' ? () => source.pull(this) : () => undefined
      this._cancelAlgorithm = typeof source.cancel === 'function' ? (reason) => source.cancel(reason) : () => undefined
      this._runStart(source.start)
    }

    get desiredSize() {
      const state = this._stream._state
      if (state === 'errored') return null
      if (state === 'closed') return 0
      return this._hwm - this._queueTotalSize
    }

    enqueue(chunk) {
      if (!this._canCloseOrEnqueue()) throw new TypeError('Cannot enqueue')
      const stream = this._stream
      if (stream._reader !== undefined && stream._reader._readRequests.length > 0) {
        streamFulfillReadRequest(stream, chunk, false)
      } else {
        const size = this._sizeAlgorithm(chunk)
        if (!isNonNegativeNumber(size) || size === Infinity) {
          const error = new RangeError('Invalid chunk size')
          this.error(error)
          throw error
        }
        enqueueValue(this, chunk, size)
      }
      this._callPullIfNeeded()
    }

    close() {
      if (!this._canCloseOrEnqueue()) throw new TypeError('Cannot close')
      this._closeRequested = true
      if (this._queue.length === 0) streamClose(this._stream)
    }

    error(error) {
      if (this._stream._state !== 'readable') return
      this._resetQueue()
      streamError(this._stream, error)
    }

    _runStart(startAlgorithm) {
      if (typeof startAlgorithm !== 'function') {
        this._started = true
        return
      }
      Promise.resolve(startAlgorithm(this)).then(
        () => {
          this._started = true
          this._callPullIfNeeded()
        },
        (error) => this.error(error),
      )
    }

    _canCloseOrEnqueue() {
      return !this._closeRequested && this._stream._state === 'readable'
    }

    _shouldCallPull() {
      const stream = this._stream
      if (!this._canCloseOrEnqueue()) return false
      if (!this._started) return false
      if (stream._reader !== undefined && stream._reader._readRequests.length > 0) return true
      const desiredSize = this.desiredSize
      return desiredSize !== null && desiredSize > 0
    }

    _callPullIfNeeded() {
      if (!this._shouldCallPull()) return
      if (this._pulling) {
        this._pullAgain = true
        return
      }
      this._pulling = true
      Promise.resolve(this._pullAlgorithm()).then(
        () => {
          this._pulling = false
          if (!this._pullAgain) return
          this._pullAgain = false
          this._callPullIfNeeded()
        },
        (error) => {
          this._pulling = false
          this.error(error)
        },
      )
    }

    _resetQueue() {
      this._queue = []
      this._queueTotalSize = 0
    }

    _pullSteps(request) {
      const stream = this._stream
      if (this._queue.length > 0) {
        const chunk = dequeueValue(this)
        if (this._closeRequested && this._queue.length === 0) streamClose(stream)
        else this._callPullIfNeeded()
        request.chunk(chunk)
        return
      }
      stream._reader._readRequests.push(request)
      this._callPullIfNeeded()
    }

    _cancelSteps(reason) {
      this._resetQueue()
      return this._cancelAlgorithm(reason)
    }

    _releaseSteps() {}
  }

  const releaseDefaultReader = (reader) => {
    genericReaderRelease(reader)
    const error = new TypeError('Reader was released')
    const requests = reader._readRequests
    reader._readRequests = []
    for (const request of requests) request.error(error)
  }

  class ReadableStreamDefaultReader {
    constructor(stream) {
      if (streamLocked(stream)) throw new TypeError('ReadableStream is locked to another reader')
      this._kind = 'default'
      this._stream = stream
      this._readRequests = []
      this._closed = makeClosed()
      stream._reader = this
    }

    get closed() {
      return this._closed.promise
    }

    read() {
      if (this._stream === undefined) return Promise.reject(new TypeError('Reader has no stream'))
      const { promise, resolve, reject } = Promise.withResolvers()
      const request = {
        chunk: (chunk) => resolve({ value: chunk, done: false }),
        close: () => resolve({ value: undefined, done: true }),
        error: (error) => reject(error),
      }
      this._read(request)
      return promise
    }

    _read(request) {
      const stream = this._stream
      stream._disturbed = true
      if (stream._state === 'closed') request.close()
      else if (stream._state === 'errored') request.error(stream._storedError)
      else stream._controller._pullSteps(request)
    }

    cancel(reason) {
      return readerCancel(this, reason)
    }

    releaseLock() {
      if (this._stream === undefined) return
      releaseDefaultReader(this)
    }

    [Symbol.asyncIterator]() {
      return this
    }
  }

  class ReadableStreamIterator {
    constructor(stream, options) {
      this._reader = stream.getReader()
      this._preventCancel = options.preventCancel === true
    }

    async next() {
      const result = await this._reader.read().catch((error) => {
        this._reader.releaseLock()
        throw error
      })
      if (result.done) {
        this._reader.releaseLock()
        return { value: undefined, done: true }
      }
      return { value: result.value, done: false }
    }

    async return(value) {
      if (this._preventCancel) {
        this._reader.releaseLock()
        return { value, done: true }
      }
      await this._reader.cancel(value).catch(noop)
      this._reader.releaseLock()
      return { value, done: true }
    }

    [Symbol.asyncIterator]() {
      return this
    }
  }

  class ReadableStream {
    constructor(source = {}, strategy = {}) {
      this._state = 'readable'
      this._storedError = undefined
      this._reader = undefined
      this._disturbed = false
      this._isByte = false
      const underlyingSource = source === null || source === undefined ? {} : source
      const queuingStrategy = strategy === null || strategy === undefined ? {} : strategy
      if (underlyingSource.type === 'bytes') {
        this._isByte = true
        this._controller = new globalThis.__streams.ReadableByteStreamController(this, underlyingSource, queuingStrategy)
        return
      }
      this._controller = new ReadableStreamDefaultController(this, underlyingSource, queuingStrategy)
    }

    get locked() {
      return streamLocked(this)
    }

    getReader(options = {}) {
      if (streamLocked(this)) throw new TypeError('ReadableStream is locked to another reader')
      if (options.mode === 'byob') return new globalThis.__streams.ReadableStreamBYOBReader(this)
      return new ReadableStreamDefaultReader(this)
    }

    cancel(reason) {
      if (streamLocked(this)) return Promise.reject(new TypeError('Cannot cancel a locked stream'))
      return streamCancel(this, reason)
    }

    values(options = {}) {
      return new ReadableStreamIterator(this, options)
    }

    [Symbol.asyncIterator](options) {
      return new ReadableStreamIterator(this, options ?? {})
    }
  }

  globalThis.__streams.ReadableStreamDefaultController = ReadableStreamDefaultController
  globalThis.__streams.ReadableStreamDefaultReader = ReadableStreamDefaultReader
  globalThis.__streams.ReadableStream = ReadableStream
  globalThis.ReadableStream = ReadableStream
}
installReadableStream(globalThis)
