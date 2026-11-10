// The readable byte stream (`type: "bytes"`): the byte controller with its
// `byobRequest`. A BYOB `read(view)` transfers the caller's buffer (per spec the
// view is detached and unusable afterwards) and settles with a fresh view over
// the moved bytes. While the queue is empty that buffer is handed straight to the
// source through `controller.byobRequest` — zero-copy. When it is satisfied from
// the internal queue the bytes are copied in, exactly as the spec's
// `ReadableByteStreamControllerFillPullIntoDescriptorFromQueue` prescribes. The
// BYOB reader lives in `byob-reader.js`. Installed at boot by `engine/boot.rs`.
function installByteStreamController(globalThis) {
  const {
    extractHighWaterMark,
    streamClose,
    streamError,
    streamFulfillReadRequest,
    streamFulfillReadIntoRequest,
    transferBuffer,
  } = globalThis.__streams

  const isTypedArray = (view) => ArrayBuffer.isView(view) && !(view instanceof DataView)
  const elementSizeFor = (view) => (isTypedArray(view) ? view.BYTES_PER_ELEMENT : 1)
  const ctorFor = (view) => (isTypedArray(view) ? view.constructor : DataView)

  const descriptorOf = (buffer, byteOffset, byteLength, min, ctor, elementSize, kind) => ({
    buffer,
    byteOffset,
    byteLength,
    bytesFilled: 0,
    min,
    ctor,
    elementSize,
    kind,
  })

  class ReadableByteStreamController {
    constructor(stream, source, strategy) {
      if (strategy.size !== undefined) throw new RangeError('A byte stream does not support a size algorithm')
      if (source.autoAllocateChunkSize === 0) throw new TypeError('autoAllocateChunkSize must be positive')
      this._stream = stream
      this._hwm = extractHighWaterMark(strategy, 0)
      this._autoAllocateChunkSize = source.autoAllocateChunkSize
      this._queue = []
      this._queueTotalSize = 0
      this._pendingPullIntos = []
      this._byobRequest = null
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

    get byobRequest() {
      if (this._byobRequest === null && this._pendingPullIntos.length > 0) {
        const descriptor = this._pendingPullIntos[0]
        const view = new Uint8Array(
          descriptor.buffer,
          descriptor.byteOffset + descriptor.bytesFilled,
          descriptor.byteLength - descriptor.bytesFilled,
        )
        this._byobRequest = new globalThis.__streams.ReadableStreamBYOBRequest(this, view)
      }
      return this._byobRequest
    }

    enqueue(chunk) {
      if (!ArrayBuffer.isView(chunk)) throw new TypeError('enqueue requires an ArrayBufferView')
      if (chunk.byteLength === 0) throw new TypeError('The chunk must not be zero-length')
      if (this._closeRequested || this._stream._state !== 'readable') throw new TypeError('Cannot enqueue')
      if (this._pendingPullIntos.length > 0) {
        this._fillFromChunk(this._pendingPullIntos[0], chunk)
        return
      }
      const reader = this._stream._reader
      if (reader !== undefined && reader._kind === 'default' && reader._readRequests.length > 0) {
        streamFulfillReadRequest(this._stream, chunk, false)
      } else {
        this._enqueueView(chunk)
      }
      this._callPullIfNeeded()
    }

    close() {
      if (this._closeRequested) throw new TypeError('The stream is already closing')
      if (this._stream._state !== 'readable') throw new TypeError('Cannot close')
      if (this._queueTotalSize > 0) {
        this._closeRequested = true
        return
      }
      this._closeInternal()
    }

    error(error) {
      if (this._stream._state !== 'readable') return
      this._reset()
      streamError(this._stream, error)
    }

    _fillFromChunk(descriptor, chunk) {
      const remaining = descriptor.byteLength - descriptor.bytesFilled
      const toCopy = Math.min(chunk.byteLength, remaining)
      const dest = new Uint8Array(descriptor.buffer, descriptor.byteOffset + descriptor.bytesFilled, toCopy)
      dest.set(chunk.subarray(0, toCopy))
      descriptor.bytesFilled += toCopy
      this._invalidateBYOBRequest()
      if (descriptor.bytesFilled >= descriptor.min) {
        this._pendingPullIntos.shift()
        this._commit(descriptor, false)
      }
      const rest = chunk.subarray(toCopy)
      if (rest.byteLength > 0) this._enqueueView(rest)
      this._callPullIfNeeded()
    }

    _pullSteps(request) {
      const stream = this._stream
      if (this._queueTotalSize > 0) {
        const view = this._dequeueView()
        if (this._closeRequested && this._queueTotalSize === 0) streamClose(stream)
        else this._callPullIfNeeded()
        request.chunk(view)
        return
      }
      if (this._autoAllocateChunkSize !== undefined) {
        const buffer = new ArrayBuffer(this._autoAllocateChunkSize)
        this._pendingPullIntos.push(descriptorOf(buffer, 0, this._autoAllocateChunkSize, 1, Uint8Array, 1, 'default'))
      }
      stream._reader._readRequests.push(request)
      this._callPullIfNeeded()
    }

    _pullInto(view, min, request) {
      const stream = this._stream
      const byteOffset = view.byteOffset
      const byteLength = view.byteLength
      const elementSize = elementSizeFor(view)
      const ctor = ctorFor(view)
      const descriptor = descriptorOf(transferBuffer(view.buffer), byteOffset, byteLength, min * elementSize, ctor, elementSize, 'byob')
      if (this._pendingPullIntos.length > 0) {
        this._pendingPullIntos.push(descriptor)
        stream._reader._readIntoRequests.push(request)
        return
      }
      if (stream._state === 'closed') {
        request.close(new descriptor.ctor(descriptor.buffer, byteOffset, 0))
        return
      }
      if (this._queueTotalSize > 0) {
        if (this._fillFromQueue(descriptor)) {
          request.chunk(this._convert(descriptor))
          this._handleQueueDrain()
          return
        }
        if (this._closeRequested) {
          const error = new TypeError('The byte stream is closing with fewer bytes than requested')
          this.error(error)
          request.error(error)
          return
        }
      }
      this._pendingPullIntos.push(descriptor)
      stream._reader._readIntoRequests.push(request)
      this._callPullIfNeeded()
    }

    _fillFromQueue(descriptor) {
      while (this._queueTotalSize > 0) {
        const remaining = descriptor.byteLength - descriptor.bytesFilled
        if (remaining <= 0) break
        const entry = this._queue[0]
        const toCopy = Math.min(entry.view.byteLength, remaining)
        const dest = new Uint8Array(descriptor.buffer, descriptor.byteOffset + descriptor.bytesFilled, toCopy)
        dest.set(entry.view.subarray(0, toCopy))
        descriptor.bytesFilled += toCopy
        this._queueTotalSize -= toCopy
        if (toCopy === entry.view.byteLength) this._queue.shift()
        else entry.view = entry.view.subarray(toCopy)
      }
      return descriptor.bytesFilled >= descriptor.min
    }

    _handleQueueDrain() {
      if (this._queueTotalSize === 0 && this._closeRequested) this._closeInternal()
      else this._callPullIfNeeded()
    }

    _processQueue() {
      while (this._pendingPullIntos.length > 0 && this._queueTotalSize > 0) {
        const descriptor = this._pendingPullIntos[0]
        if (!this._fillFromQueue(descriptor)) break
        this._pendingPullIntos.shift()
        this._commit(descriptor, false)
      }
    }

    _respond(bytesWritten) {
      if (this._pendingPullIntos.length === 0) throw new TypeError('There is no pending pull-into request')
      const descriptor = this._pendingPullIntos[0]
      if (this._stream._state === 'closed') {
        if (bytesWritten !== 0) throw new TypeError('Cannot respond with data in the closed state')
      } else {
        if (bytesWritten === 0) throw new TypeError('bytesWritten must be greater than zero')
        if (descriptor.bytesFilled + bytesWritten > descriptor.byteLength) throw new RangeError('bytesWritten is out of range')
      }
      descriptor.bytesFilled += bytesWritten
      this._invalidateBYOBRequest()
      this._respondInternal(descriptor)
    }

    _respondWithNewView(view) {
      if (this._pendingPullIntos.length === 0) throw new TypeError('There is no pending pull-into request')
      const descriptor = this._pendingPullIntos[0]
      const byteOffset = view.byteOffset
      const byteLength = view.byteLength
      descriptor.buffer = transferBuffer(view.buffer)
      descriptor.byteOffset = byteOffset
      descriptor.bytesFilled = byteLength
      this._invalidateBYOBRequest()
      this._respondInternal(descriptor)
    }

    _respondInternal(descriptor) {
      if (this._stream._state === 'closed') {
        this._pendingPullIntos.shift()
        this._commit(descriptor, true)
        return
      }
      if (descriptor.bytesFilled < descriptor.min) return
      this._pendingPullIntos.shift()
      this._commit(descriptor, false)
      this._processQueue()
      this._callPullIfNeeded()
    }

    _convert(descriptor) {
      const buffer = transferBuffer(descriptor.buffer)
      return new descriptor.ctor(buffer, descriptor.byteOffset, descriptor.bytesFilled / descriptor.elementSize)
    }

    _commit(descriptor, done) {
      const filled = this._convert(descriptor)
      if (descriptor.kind === 'default') streamFulfillReadRequest(this._stream, filled, done)
      else streamFulfillReadIntoRequest(this._stream, filled, done)
    }

    // Per spec `ReadableByteStreamControllerClose`, a pending pull-into is left
    // in place: the source fulfils it with `byobRequest.respond(0)` after
    // closing. Only the stream state flips here.
    _closeInternal() {
      streamClose(this._stream)
    }

    _dequeueView() {
      const entry = this._queue.shift()
      this._queueTotalSize -= entry.view.byteLength
      return entry.view
    }

    _enqueueView(view) {
      this._queue.push({ view })
      this._queueTotalSize += view.byteLength
    }

    _invalidateBYOBRequest() {
      if (this._byobRequest === null) return
      this._byobRequest._controller = undefined
      this._byobRequest._view = null
      this._byobRequest = null
    }

    _reset() {
      this._invalidateBYOBRequest()
      this._pendingPullIntos = []
      this._queue = []
      this._queueTotalSize = 0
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

    _shouldCallPull() {
      const stream = this._stream
      if (stream._state !== 'readable' || this._closeRequested || !this._started) return false
      const reader = stream._reader
      if (reader !== undefined && reader._kind === 'default' && reader._readRequests.length > 0) return true
      if (reader !== undefined && reader._kind === 'byob' && reader._readIntoRequests.length > 0) return true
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

    _cancelSteps(reason) {
      this._reset()
      return this._cancelAlgorithm(reason)
    }

    _releaseSteps() {
      this._invalidateBYOBRequest()
    }
  }

  globalThis.__streams.ReadableByteStreamController = ReadableByteStreamController
}
installByteStreamController(globalThis)
