// rt:workers parent — the in-worker `parentPort` surface.

import { signal } from '../signals.js'
import { isWorker, op } from './bridge.js'

const messages = signal([])
if (isWorker()) op('op_sig_watch', op('op_worker_port_cell'), messages)

/**
 * The in-worker surface for talking to the parent thread.
 *
 * Receive is a signal (`messages`), not an event emitter: it holds the batch of
 * messages delivered on the most recent tick by the runtime's native drain.
 * Post is one-way (`postMessage`).
 */
export const parentPort = {
  /** Send a message to the parent thread. */
  postMessage(value) {
    op('op_worker_post_to_parent', value)
  },
  /** A signal holding the messages most recently delivered by the parent. */
  messages,
}
