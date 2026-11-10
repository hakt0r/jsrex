// `TransformStream`: a `readable`/`writable` pair entangled by a transformer.
// The readable side's queue drives backpressure back to the writable side (the
// default readable highWaterMark is 0), `flush` runs before the readable side
// closes, and an error on either side errors both. Installed at boot by
// `engine/boot.rs`.
function installTransformStream(globalThis) {
  const { noop } = globalThis.__streams

  class TransformStreamDefaultController {
    constructor(stream) {
      this._stream = stream
    }

    get desiredSize() {
      return this._stream._readableController.desiredSize
    }

    enqueue(chunk) {
      const stream = this._stream
      const readable = stream._readableController
      if (readable._closeRequested || readable._stream._state !== 'readable') {
        throw new TypeError('Cannot enqueue into the transform stream')
      }
      readable.enqueue(chunk)
      const backpressure = readable.desiredSize !== null && readable.desiredSize <= 0
      if (backpressure && !stream._backpressure) stream._setBackpressure(true)
    }

    error(reason) {
      this._stream._error(reason)
    }

    terminate() {
      const stream = this._stream
      if (stream._readableController._stream._state === 'readable') stream._readableController.close()
      stream._error(new TypeError('The transform stream was terminated'))
    }
  }

  class TransformStream {
    constructor(transformer = {}, writableStrategy = {}, readableStrategy = {}) {
      this._transformer = transformer === null || transformer === undefined ? {} : transformer
      if (this._transformer.readableType !== undefined || this._transformer.writableType !== undefined) {
        throw new RangeError('The readableType/writableType options are reserved')
      }
      this._backpressure = undefined
      this._backpressurePromise = Promise.resolve()
      this._revive = null
      this._controller = new TransformStreamDefaultController(this)
      this._readableController = undefined
      this.readable = new globalThis.__streams.ReadableStream(
        { pull: () => this._pull(), cancel: (reason) => this._cancelReadable(reason) },
        readableStrategy,
      )
      this._readableController = this.readable._controller
      this.writable = new globalThis.__streams.WritableStream(
        {
          write: (chunk) => this._write(chunk),
          close: () => this._flush(),
          abort: (reason) => this._abortWritable(reason),
        },
        writableStrategy,
      )
      this._setBackpressure(true)
      if (typeof this._transformer.start === 'function') {
        Promise.resolve(this._transformer.start(this._controller)).then(noop, (error) => this._error(error))
      }
    }

    _setBackpressure(value) {
      if (this._backpressure === value) return
      if (this._revive) this._revive.resolve()
      const { promise, resolve } = Promise.withResolvers()
      this._backpressurePromise = promise
      this._revive = { resolve }
      this._backpressure = value
    }

    _pull() {
      this._setBackpressure(false)
      return this._backpressurePromise
    }

    _write(chunk) {
      if (this._backpressure) return this._backpressurePromise.then(() => this._performTransform(chunk))
      return this._performTransform(chunk)
    }

    _performTransform(chunk) {
      return Promise.resolve()
        .then(() => this._transformChunk(chunk))
        .then(noop, (error) => {
          this._error(error)
          return Promise.reject(error)
        })
    }

    _transformChunk(chunk) {
      const transform = this._transformer.transform
      if (typeof transform !== 'function') {
        this._controller.enqueue(chunk)
        return undefined
      }
      return transform.call(this._transformer, chunk, this._controller)
    }

    _flush() {
      const flush = this._transformer.flush
      const finish = () => {
        const readable = this._readableController
        if (readable._stream._state === 'readable' && !readable._closeRequested) readable.close()
      }
      if (typeof flush !== 'function') {
        finish()
        return undefined
      }
      return Promise.resolve()
        .then(() => flush.call(this._transformer, this._controller))
        .then(finish, (error) => {
          this._error(error)
          return Promise.reject(error)
        })
    }

    _abortWritable(reason) {
      this._readableController.error(reason)
      const cancel = this._transformer.cancel
      if (typeof cancel !== 'function') return undefined
      return Promise.resolve().then(() => cancel.call(this._transformer, reason))
    }

    _cancelReadable(reason) {
      if (this.writable !== undefined) this.writable._controller.error(reason)
      const cancel = this._transformer.cancel
      if (typeof cancel !== 'function') return undefined
      return Promise.resolve().then(() => cancel.call(this._transformer, reason))
    }

    _error(error) {
      if (this._readableController !== undefined) this._readableController.error(error)
      if (this.writable !== undefined) this.writable._controller.error(error)
    }
  }

  globalThis.__streams.TransformStreamDefaultController = TransformStreamDefaultController
  globalThis.__streams.TransformStream = TransformStream
  globalThis.TransformStream = TransformStream
  globalThis.TransformStreamDefaultController = TransformStreamDefaultController
}
installTransformStream(globalThis)
