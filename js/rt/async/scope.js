// rt:async scope — structured concurrency tied to an AbortSignal.

let active = null

/**
 * Register a disposer with the scope whose body is currently running.
 *
 * Synchronous resource constructors (the signal surfaces) call this so a
 * watcher created inside `scope(signal, (s) => { ... })` is disposed with it.
 * Returns whether a scope was active.
 */
export const trackInScope = (disposer) => {
  if (active === null) return false
  active.track(disposer)
  return true
}

const withActive = (scope, fn) => {
  const previous = active
  active = scope
  try {
    return fn()
  } finally {
    active = previous
  }
}

/**
 * A structured-concurrency scope.
 *
 * Every resource registered with `track` belongs to the scope. Signal
 * constructors (`fileSignal`, `envSignal`, `timeSignal`, …) register themselves
 * automatically when called while the body runs synchronously; a watcher
 * created after an `await` must be passed to `track` explicitly. Ending the
 * scope — explicitly, or because its signal aborted — runs those disposers
 * last-in-first-out, and cascades into child scopes. Because the scope is
 * linked to an `AbortSignal`, disposing it aborts that signal, so tasks racing
 * it (`join(..., { signal })`, or any work observing the signal) stop too.
 */
export class Scope {
  /** @param {AbortSignal|null} [signal] */
  constructor(signal = null) {
    this._disposers = []
    this._disposed = false
    this._signal = signal ?? null
    this._detach = null

    if (this._signal) {
      if (this._signal.aborted) {
        this.dispose()
      } else {
        const onAbort = () => this.dispose()
        this._signal.addEventListener('abort', onAbort, { once: true })
        this._detach = () => this._signal.removeEventListener('abort', onAbort)
      }
    }
  }

  get signal() {
    return this._signal
  }

  get disposed() {
    return this._disposed
  }

  /**
   * Register a disposable. If the scope has already ended, the disposer runs
   * immediately. Returns a function that removes it without running it.
   */
  track(disposer) {
    if (typeof disposer !== 'function') {
      throw new TypeError('scope.track requires a disposer function')
    }
    if (this._disposed) {
      disposer()
      return () => {}
    }
    this._disposers.push(disposer)
    let active = true
    return () => {
      if (!active) return
      active = false
      const index = this._disposers.indexOf(disposer)
      if (index >= 0) this._disposers.splice(index, 1)
    }
  }

  /** A child scope whose disposal is cascaded from this one. */
  child(signal = this._signal) {
    const child = new Scope(signal)
    this.track(() => child.dispose())
    return child
  }

  /** End the scope: run every disposer, last-in-first-out. Idempotent. */
  dispose() {
    if (this._disposed) return
    this._disposed = true
    if (this._detach) {
      this._detach()
      this._detach = null
    }
    const disposers = this._disposers
    this._disposers = []
    for (let i = disposers.length - 1; i >= 0; i--) disposers[i]()
  }
}

/**
 * Run `fn` inside a fresh scope tied to `signal`, and return its result.
 *
 * The scope ends when the body settles (for an async body) or returns, or
 * earlier if `signal` aborts. `fn` receives the scope so it can `track`
 * resources or create child scopes.
 *
 * @template T
 * @param {AbortSignal|null} signal
 * @param {(scope: Scope) => T} fn
 * @returns {T}
 */
export function scope(signal, fn) {
  if (typeof fn !== 'function') {
    throw new TypeError('scope(signal, fn) requires fn to be a function')
  }
  const s = new Scope(signal)
  try {
    const result = withActive(s, () => fn(s))
    if (result && typeof result.then === 'function') {
      return Promise.resolve(result).finally(() => s.dispose())
    }
    s.dispose()
    return result
  } catch (error) {
    s.dispose()
    throw error
  }
}
