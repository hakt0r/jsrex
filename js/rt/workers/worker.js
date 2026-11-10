// rt:workers worker — the parent-side Worker across the runtime's cells.

import { effect, signal } from '../signals.js'
import { op } from './bridge.js'

/** Worker lifecycle codes, mirrored from `rt_workers::WorkerState`. */
export const RUNNING = 0
export const TERMINATED = 1

/**
 * A worker running on its own thread, constructed from a module specifier.
 *
 * `state` and `messages` are signals bound to native cells, so the tick's
 * `op_sig_drain` applies both inside the same batch. `messages` holds the batch
 * of messages that arrived on the most recent tick; `state` is `RUNNING` or
 * `TERMINATED`.
 */
export class Worker {
  #id
  #state
  #messages
  #detachAbort = null
  #pinned = false

  /**
   * @param {string} specifier module URL or `rt:` specifier to run in the worker
   * @param {{ name?: string, importMap?: string, signal?: AbortSignal }} [options]
   */
  constructor(specifier, options = {}) {
    if (typeof specifier !== 'string') {
      throw new TypeError('Worker requires a module specifier string')
    }
    const [id, stateCell, messagesCell] = op(
      'op_worker_spawn',
      specifier,
      options.name ?? null,
      options.importMap ?? null,
    )
    this.#id = id
    this.#state = signal(RUNNING)
    this.#messages = signal([])
    op('op_sig_watch', stateCell, this.#state)
    op('op_sig_watch', messagesCell, this.#messages)

    // A live worker is work for the parent's loop even when the worker runtime
    // owns no listener of its own.
    this.#pinned = true
    globalThis.__jsrexPin?.()
    effect(() => {
      if (this.#state.value !== TERMINATED || !this.#pinned) return
      this.#pinned = false
      globalThis.__jsrexUnpin?.()
    })

    if (options.signal) {
      if (options.signal.aborted) {
        this.terminate()
      } else {
        const onAbort = () => this.terminate()
        options.signal.addEventListener('abort', onAbort, { once: true })
        this.#detachAbort = () => options.signal.removeEventListener('abort', onAbort)
      }
    }
  }

  /** The native worker id. */
  get id() {
    return this.#id
  }

  /** A signal holding this worker's lifecycle code. */
  get state() {
    return this.#state
  }

  /** A signal holding the messages that arrived on the latest tick. */
  get messages() {
    return this.#messages
  }

  /** Whether the worker has been observed as terminated. */
  get terminated() {
    return this.#state.value === TERMINATED
  }

  /** Send a message to the worker. */
  postMessage(value) {
    if (this.terminated) {
      throw new Error('Worker: cannot postMessage after termination')
    }
    op('op_worker_post', this.#id, value)
  }

  /** Ask the worker to stop without waiting for it. */
  terminate() {
    if (this.#detachAbort) {
      this.#detachAbort()
      this.#detachAbort = null
    }
    if (this.terminated) return
    op('op_worker_terminate', this.#id)
  }

  /** Stop the worker and await its clean exit. */
  async shutdown() {
    if (this.#detachAbort) {
      this.#detachAbort()
      this.#detachAbort = null
    }
    await op('op_worker_shutdown', this.#id)
    this.#state.value = TERMINATED
  }
}
