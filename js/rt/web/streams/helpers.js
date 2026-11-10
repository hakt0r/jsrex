// Boot-internal shared pieces for the streams fragments: the queuing strategies
// and the stream state machine every controller and reader drives. Exposed on
// `globalThis.__streams`; `readable.js`, `byob.js`, `writable.js`, `transform.js`
// and `pipe.js` are built on it. Installed at boot by `engine/boot.rs`.
function installStreamHelpers(globalThis) {
  const noop = () => {}
  const defaultSize = () => 1

  const isNonNegativeNumber = (value) => typeof value === 'number' && Number.isFinite(value) && value >= 0

  const extractHighWaterMark = (strategy, fallback) => {
    const mark = strategy.highWaterMark
    if (mark === undefined || mark === null) return fallback
    if (Number.isNaN(mark) || mark < 0) throw new RangeError('Invalid highWaterMark')
    return mark
  }

  const extractSizeAlgorithm = (strategy) => {
    const size = strategy.size
    if (typeof size !== 'function') return defaultSize
    return (chunk) => size(chunk)
  }

  class CountQueuingStrategy {
    constructor(init = {}) {
      this.highWaterMark = init.highWaterMark
    }

    size() {
      return 1
    }
  }

  class ByteLengthQueuingStrategy {
    constructor(init = {}) {
      this.highWaterMark = init.highWaterMark
    }

    size(chunk) {
      return chunk.byteLength
    }
  }

  const makeClosed = () => {
    const { promise, resolve, reject } = Promise.withResolvers()
    promise.catch(noop)
    return {
      promise,
      resolve: () => resolve(undefined),
      reject: (error) => reject(error),
      release: () => reject(new TypeError('Reader was released')),
    }
  }

  const transferBuffer = (buffer) => {
    if (typeof buffer.transfer === 'function') return buffer.transfer()
    if (typeof buffer.transferToFixedLength === 'function') return buffer.transferToFixedLength()
    return buffer.slice(0)
  }

  const streamLocked = (stream) => stream._reader !== undefined
  const writableLocked = (stream) => stream._writer !== undefined

  const streamClose = (stream) => {
    stream._state = 'closed'
    const reader = stream._reader
    if (reader === undefined) return
    reader._closed.resolve()
    if (reader._kind !== 'default') return
    const requests = reader._readRequests
    reader._readRequests = []
    for (const request of requests) request.close()
  }

  const streamError = (stream, error) => {
    stream._state = 'errored'
    stream._storedError = error
    const reader = stream._reader
    if (reader === undefined) return
    reader._closed.reject(error)
    const requests = reader._kind === 'default' ? reader._readRequests : reader._readIntoRequests
    if (reader._kind === 'default') reader._readRequests = []
    else reader._readIntoRequests = []
    for (const request of requests) request.error(error)
  }

  const streamFulfillReadRequest = (stream, chunk, done) => {
    const request = stream._reader._readRequests.shift()
    if (done) request.close()
    else request.chunk(chunk)
  }

  const streamFulfillReadIntoRequest = (stream, chunk, done) => {
    const request = stream._reader._readIntoRequests.shift()
    if (done) request.close(chunk)
    else request.chunk(chunk)
  }

  const streamCancel = (stream, reason) => {
    stream._disturbed = true
    if (stream._state === 'closed') return Promise.resolve(undefined)
    if (stream._state === 'errored') return Promise.reject(stream._storedError)
    streamClose(stream)
    const reader = stream._reader
    if (reader !== undefined && reader._kind === 'byob') {
      const requests = reader._readIntoRequests
      reader._readIntoRequests = []
      for (const request of requests) request.close(undefined)
    }
    return Promise.resolve(stream._controller._cancelSteps(reason)).then(noop)
  }

  const genericReaderRelease = (reader) => {
    const stream = reader._stream
    reader._closed.release()
    if (stream._state === 'readable') stream._controller._releaseSteps()
    stream._reader = undefined
    reader._stream = undefined
  }

  const readerCancel = (reader, reason) => {
    if (reader._stream === undefined) return Promise.reject(new TypeError('Reader has no stream'))
    return streamCancel(reader._stream, reason)
  }

  globalThis.CountQueuingStrategy = CountQueuingStrategy
  globalThis.ByteLengthQueuingStrategy = ByteLengthQueuingStrategy

  globalThis.__streams = {
    noop,
    isNonNegativeNumber,
    extractHighWaterMark,
    extractSizeAlgorithm,
    CountQueuingStrategy,
    ByteLengthQueuingStrategy,
    makeClosed,
    transferBuffer,
    streamLocked,
    writableLocked,
    streamClose,
    streamError,
    streamFulfillReadRequest,
    streamFulfillReadIntoRequest,
    streamCancel,
    genericReaderRelease,
    readerCancel,
  }
}
installStreamHelpers(globalThis)
