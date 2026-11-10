// The Web Locks API, installed at boot by `engine/boot.rs` after `web.js` (for
// `navigator`) and `message.js`. The manager itself is process-global in Rust,
// so requests from every runtime in the process contend for the same names.
function installWebLocks(globalThis) {
  const ops = globalThis.Deno.core.ops

  const randomClientId = () =>
    Array.from(ops.op_web_random(8), (byte) => byte.toString(16).padStart(2, '0')).join('')

  const CLIENT_ID = randomClientId()
  let nextRequestId = 0

  const abortError = () => new globalThis.DOMException('The lock request was aborted', 'AbortError')

  const abortReason = (signal) => signal.reason ?? abortError()

  const checkedMode = (mode) => {
    if (mode === 'exclusive' || mode === 'shared') return mode
    throw new TypeError(`navigator.locks.request: invalid mode '${mode}'`)
  }

  const parseOptions = (options, callback) => {
    if (typeof options === 'function') {
      return { callback: options, mode: 'exclusive', ifAvailable: false, signal: undefined }
    }
    const dict = options ?? {}
    if (typeof callback !== 'function') {
      throw new TypeError('navigator.locks.request: a callback function is required')
    }
    // `steal` is accepted but keeps normal FIFO behaviour: bypassing a live
    // holder would need the holder's runtime to cooperate, and queueing never
    // deadlocks.
    return {
      callback,
      mode: checkedMode(dict.mode ?? 'exclusive'),
      ifAvailable: Boolean(dict.ifAvailable),
      signal: dict.signal,
    }
  }

  const invoke = (callback, value) => Promise.resolve().then(() => callback(value))

  const lockOf = (name, mode) => ({ name, mode })

  const query = () => Promise.resolve().then(() => ops.op_web_locks_query())

  const request = (name, options, callback) => {
    const { callback: handler, mode, ifAvailable, signal } = parseOptions(options, callback)
    const lockName = String(name)

    if (signal?.aborted) return Promise.reject(abortReason(signal))

    const requestId = `${CLIENT_ID}:${++nextRequestId}`
    const acquire = ops.op_web_locks_acquire(lockName, CLIENT_ID, requestId, mode, ifAvailable)
    const release = () => ops.op_web_locks_release(lockName, requestId)

    let state = 'pending'
    const onAbort = () => {
      if (state !== 'pending') return
      state = 'aborted'
      release()
    }
    if (signal !== undefined && signal !== null) signal.addEventListener('abort', onAbort, { once: true })
    const detach = () => {
      if (signal !== undefined && signal !== null) signal.removeEventListener('abort', onAbort)
    }

    const keep = (value) => {
      release()
      return value
    }
    const rethrow = (error) => {
      release()
      throw error
    }

    const settle = (granted) => {
      if (state === 'aborted') {
        detach()
        return Promise.reject(abortReason(signal))
      }
      if (!granted) {
        detach()
        state = 'done'
        if (ifAvailable) return invoke(handler, null)
        return Promise.reject(abortError())
      }
      state = 'granted'
      detach()
      return invoke(handler, lockOf(lockName, mode)).then(keep, rethrow)
    }

    return acquire.then(settle)
  }

  globalThis.navigator.locks = { request, query }
}
installWebLocks(globalThis)
