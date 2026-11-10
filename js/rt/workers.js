// rt:workers — worker threads and message passing (Track H).
//
//   import { Worker, parentPort } from 'rt:workers'
//
// A worker is another jsrex runtime on its own OS thread. This file is the JS
// surface; the native side is the `op_worker_*` op set (rt-workers crate),
// which `rt-core` registers.
//
// Contract rules that shape the surface (contracts.md §3):
//   * no EventEmitter — receiving is a *signal*, not a callback. A worker's
//     arrivals land as one signal update per tick (the batch rule, §4).
//   * the only bridge is `core.op(name, ...args)`.
//
// Op protocol (parent side):
//   op_worker_spawn(specifier, name?, importMap?)  -> [id, stateCell, messagesCell]
//   op_worker_post(id, value)          -> void
//   op_worker_drain()                  -> count          (once per tick)
//   op_worker_terminate(id)            -> void
//   op_worker_shutdown(id)             -> Promise<void>
// Op protocol (inside a worker, via `parentPort`):
//   op_worker_post_to_parent(value)    -> void
//   op_worker_port_cell()              -> cell           (messages signal)
//
// Both directions land in the runtime's signal cells, so the tick's single
// `op_sig_drain` applies them in one batch (contracts.md §4).
//
// The loader maps `rt:workers` to this file (rt-core::module_path); the surface
// is split by concern under `js/rt/workers/`, and this file is the barrel that
// pins the `rt:workers` export name-set.

import { isWorker } from './workers/bridge.js'
import { RUNNING, TERMINATED, Worker } from './workers/worker.js'
import { parentPort } from './workers/parent.js'
import { openSharedBuffer, shareBuffer } from './workers/shared.js'

export { isWorker, openSharedBuffer, parentPort, RUNNING, shareBuffer, TERMINATED, Worker }
