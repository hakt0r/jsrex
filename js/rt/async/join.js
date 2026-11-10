// rt:async join — await a set of tasks; results in order, first error wins.

import { reasonError } from './abort.js'

/**
 * Await a set of tasks and collect their results in input order.
 *
 * Mirrors the Rust `join_all`: the promise resolves with an array of results
 * once every task succeeds, or rejects with the first error to arrive. Pass
 * `{ signal }` to make the join itself cancellable — aborting rejects with the
 * signal's reason and stops waiting.
 *
 * @param {Iterable<Promise|any>} tasks
 * @param {{ signal?: AbortSignal }} [options]
 * @returns {Promise<any[]>}
 */
export function join(tasks, options = {}) {
  const list = Array.from(tasks, (task) => Promise.resolve(task))
  const { signal } = options
  if (!signal) return Promise.all(list)

  if (signal.aborted) return Promise.reject(reasonError(signal))
  return new Promise((resolve, reject) => {
    const onAbort = () => reject(reasonError(signal))
    signal.addEventListener('abort', onAbort, { once: true })
    Promise.all(list).then(
      (values) => {
        signal.removeEventListener('abort', onAbort)
        resolve(values)
      },
      (error) => {
        signal.removeEventListener('abort', onAbort)
        reject(error)
      },
    )
  })
}
