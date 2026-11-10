// rt:workers shared — process-shared SharedArrayBuffer publishing.

import { op } from './bridge.js'

/**
 * Publish a `SharedArrayBuffer` under `key` so any runtime in this process —
 * including a worker — can view the same shared memory.
 *
 * A SharedArrayBuffer's backing store is process-shared memory; publishing the
 * handle lets another isolate construct its own view of it. Pair with
 * {@link openSharedBuffer}. `Atomics` on the two views observe each other's
 * writes with no copy and no message channel.
 */
export function shareBuffer(key, buffer) {
  if (typeof SharedArrayBuffer === 'undefined' || !(buffer instanceof SharedArrayBuffer)) {
    throw new TypeError('shareBuffer: expected a SharedArrayBuffer')
  }
  op('op_shared_buffer_share', String(key), buffer)
  return buffer
}

/**
 * A `SharedArrayBuffer` over the memory published under `key` by
 * {@link shareBuffer} (in this runtime or any other in the process). Throws if
 * nothing is published under `key` yet.
 */
export function openSharedBuffer(key) {
  return op('op_shared_buffer_view', String(key))
}
