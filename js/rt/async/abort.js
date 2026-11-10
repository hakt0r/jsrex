// rt:async abort — the AbortError helpers shared by the surface.

/** An AbortError, matching the DOMException the platform throws for aborts. */
export function abortError(reason) {
  if (reason instanceof Error) return reason
  const message = reason === undefined ? 'The operation was aborted' : String(reason)
  if (typeof DOMException === 'function') {
    return new DOMException(message, 'AbortError')
  }
  const err = new Error(message)
  err.name = 'AbortError'
  return err
}

/** Normalize an abort reason into an Error we can reject with. */
export function reasonError(signal) {
  return abortError(signal.reason)
}
