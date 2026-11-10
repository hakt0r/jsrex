// The `ReadableStream` composition surface: `pipeTo`/`pipeThrough`, the `tee()`
// method (the algorithm lives in `tee.js`), and the static `from()`. Installed
// last, onto the class the earlier fragments defined, at boot by `engine/boot.rs`.
function installPipeSurface(globalThis) {
  const { noop, streamCancel, writableAbort, writableClose } = globalThis.__streams

  const wrapSyncIterator = (iterator) => ({
    next: () => Promise.resolve(iterator.next()),
    return: (value) =>
      typeof iterator.return === 'function' ? Promise.resolve(iterator.return(value)) : Promise.resolve({ value, done: true }),
  })

  const openAsyncIterator = (iterable) => {
    if (iterable === null || iterable === undefined) throw new TypeError('ReadableStream.from requires an iterable')
    if (typeof iterable[Symbol.asyncIterator] === 'function') return iterable[Symbol.asyncIterator]()
    if (typeof iterable[Symbol.iterator] === 'function') return wrapSyncIterator(iterable[Symbol.iterator]())
    throw new TypeError('ReadableStream.from requires an iterable or async iterable')
  }

  const fromIterable = (iterable) => {
    const iterator = openAsyncIterator(iterable)
    let stream
    const source = {
      pull: () =>
        Promise.resolve(iterator.next()).then((result) => {
          if (result === null || typeof result !== 'object') throw new TypeError('The iterator result is not an object')
          if (result.done) stream._controller.close()
          else stream._controller.enqueue(result.value)
        }),
      cancel: (reason) => (typeof iterator.return === 'function' ? iterator.return(reason) : undefined),
    }
    stream = new globalThis.__streams.ReadableStream(source, { highWaterMark: 0 })
    return stream
  }

  const pipeTo = (source, destination, options = {}) => {
    const preventClose = options.preventClose === true
    const preventAbort = options.preventAbort === true
    const preventCancel = options.preventCancel === true
    const signal = options.signal
    if (source._reader !== undefined) return Promise.reject(new TypeError('ReadableStream is locked'))
    if (destination._writer !== undefined) return Promise.reject(new TypeError('WritableStream is locked'))
    const reader = source.getReader()
    const writer = destination.getWriter()
    const { promise, resolve, reject } = Promise.withResolvers()
    let shuttingDown = false
    let abortAlgorithm = null

    const finalize = (error) => {
      reader.releaseLock()
      writer.releaseLock()
      if (signal && abortAlgorithm) signal.removeEventListener('abort', abortAlgorithm)
      if (error === undefined) resolve(undefined)
      else reject(error)
    }

    const shutdown = (action, originalError) => {
      if (shuttingDown) return
      shuttingDown = true
      Promise.resolve()
        .then(action)
        .then(
          () => finalize(originalError),
          (error) => finalize(error),
        )
    }

    const onSourceError = (error) => {
      if (preventAbort) shutdown(() => undefined, error)
      else shutdown(() => writableAbort(destination, error), error)
    }

    const onDestinationError = (error) => {
      if (preventCancel) shutdown(() => undefined, error)
      else shutdown(() => streamCancel(source, error), error)
    }

    const onChunk = (result) => {
      if (shuttingDown) return
      if (result.done) {
        if (preventClose) shutdown(() => undefined, undefined)
        else shutdown(() => writableClose(destination), undefined)
        return
      }
      writer.write(result.value).catch(onDestinationError)
      pump()
    }

    const pump = () => {
      if (shuttingDown) return
      const size = writer.desiredSize
      if (size !== null && size <= 0) {
        writer.ready.then(pump, onDestinationError)
        return
      }
      reader.read().then(onChunk, onSourceError)
    }

    if (signal !== undefined) {
      abortAlgorithm = () => {
        const error = signal.reason
        const actions = []
        if (!preventAbort && destination._state === 'writable') actions.push(() => writableAbort(destination, error))
        if (!preventCancel && source._state === 'readable') actions.push(() => streamCancel(source, error))
        shutdown(() => Promise.all(actions.map((action) => action())), error)
      }
      if (signal.aborted) {
        abortAlgorithm()
        return promise
      }
      signal.addEventListener('abort', abortAlgorithm, { once: true })
    }
    pump()
    return promise
  }

  const pipeThrough = (source, transform, options = {}) => {
    if (source._reader !== undefined) throw new TypeError('ReadableStream is locked')
    if (transform.writable._writer !== undefined) throw new TypeError('WritableStream is locked')
    pipeTo(source, transform.writable, options).catch(noop)
    return transform.readable
  }

  const ReadableStream = globalThis.__streams.ReadableStream
  ReadableStream.from = (iterable) => fromIterable(iterable)
  ReadableStream.prototype.tee = function () {
    return globalThis.__streams.tee(this)
  }
  ReadableStream.prototype.pipeTo = function (destination, options) {
    return pipeTo(this, destination, options)
  }
  ReadableStream.prototype.pipeThrough = function (transform, options) {
    return pipeThrough(this, transform, options)
  }
  globalThis.__streams.pipeTo = pipeTo
}
installPipeSurface(globalThis)
