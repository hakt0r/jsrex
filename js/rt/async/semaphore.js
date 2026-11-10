// rt:async semaphore — weighted, FIFO, cancellable.

import { reasonError } from './abort.js'

/**
 * A weighted counting semaphore.
 *
 * `acquire(weight, { signal })` resolves with a `release` function. Acquisitions
 * are fair: requests are served in order, and a request that does not fit holds
 * the queue, so a large acquisition cannot be starved by a stream of small ones.
 * Acquisition is cancellable via `signal`.
 *
 * @param {number} capacity
 */
export function semaphore(capacity) {
  if (!Number.isInteger(capacity) || capacity < 0) {
    throw new RangeError('semaphore capacity must be a non-negative integer')
  }

  let permits = capacity
  const waiters = []

  function detach(waiter) {
    if (waiter.signal && waiter.onAbort) {
      waiter.signal.removeEventListener('abort', waiter.onAbort)
      waiter.onAbort = null
    }
  }

  function makeRelease(weight) {
    let released = false
    return function release() {
      if (released) return
      released = true
      permits += weight
      pump()
    }
  }

  function pump() {
    for (let i = 0; i < waiters.length; ) {
      const waiter = waiters[i]
      if (waiter.weight <= permits) {
        permits -= waiter.weight
        waiters.splice(i, 1)
        detach(waiter)
        waiter.resolve(makeRelease(waiter.weight))
        // Do not advance `i`: the next waiter shifted into this slot.
      } else {
        break // FIFO: the head cannot be served, so neither can the rest.
      }
    }
  }

  return {
    /** Acquire `weight` permits, waiting in FIFO order. */
    acquire(weight = 1, options = {}) {
      if (!Number.isInteger(weight) || weight < 1) {
        return Promise.reject(new RangeError('semaphore.acquire requires a positive integer weight'))
      }
      if (weight > capacity) {
        return Promise.reject(new Error('acquire weight exceeds semaphore capacity'))
      }
      const { signal } = options
      if (signal && signal.aborted) return Promise.reject(reasonError(signal))

      return new Promise((resolve, reject) => {
        const waiter = { weight, resolve, reject, signal, onAbort: null }
        if (signal) {
          waiter.onAbort = () => {
            const index = waiters.indexOf(waiter)
            if (index >= 0) waiters.splice(index, 1)
            reject(reasonError(signal))
            pump()
          }
          signal.addEventListener('abort', waiter.onAbort, { once: true })
        }
        waiters.push(waiter)
        pump()
      })
    },

    /** Non-blocking: take `weight` permits if the pool is free and unqueued. */
    tryAcquire(weight = 1) {
      if (!Number.isInteger(weight) || weight < 1) {
        throw new RangeError('semaphore.tryAcquire requires a positive integer weight')
      }
      if (waiters.length === 0 && weight <= permits) {
        permits -= weight
        return makeRelease(weight)
      }
      return null
    },

    /** Permits currently free. */
    get available() {
      return permits
    },
  }
}
