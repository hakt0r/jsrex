// rt:async waitGroup — Go's sync.WaitGroup.

/**
 * A counter with an awaitable zero point.
 *
 * `add(n)` raises it, `done()` lowers it, and `wait()` resolves once it reaches
 * zero. Concurrent `wait()` calls are allowed. Matches Go: `done()` on a zero
 * counter throws, and `add` must not run concurrently with a pending `wait` in
 * a way that races the zero point.
 *
 * @returns {{ add(n?: number): void, done(): void, wait(): Promise<void>, readonly count: number }}
 */
export function waitGroup() {
  let count = 0
  const waiters = []

  return {
    add(n = 1) {
      if (!Number.isInteger(n) || n < 0) {
        throw new RangeError('waitGroup.add requires a non-negative integer')
      }
      count += n
    },
    done() {
      if (count === 0) {
        throw new Error('waitGroup.done called with a zero counter')
      }
      count -= 1
      if (count === 0) {
        for (const resolve of waiters.splice(0)) resolve()
      }
    },
    wait() {
      if (count === 0) return Promise.resolve()
      return new Promise((resolve) => waiters.push(resolve))
    },
    get count() {
      return count
    },
  }
}
