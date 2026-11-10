// rt:async — structured concurrency (Track G).
//
//   import { join, waitGroup, semaphore, scope, Scope } from 'rt:async'
//
// Engine-free and pure JS: this file is the frozen surface and runs under Deno
// today and on jsrex unchanged. The native fast path lives behind the
// `op_async_*` ops (`rt-async` crate) that `rt-core` registers; the semantics
// here are the reference the native path must match.
//
// Contract rules that shape the surface (contracts.md §3):
//   * no EventEmitter — every asynchronous result is a promise, and anything
//     that changes over time is a signal;
//   * a scope is tied to an AbortSignal; ending it disposes everything inside it
//     as a cascade.
//
// The loader maps `rt:async` to this file (rt-core::module_path); the surface is
// split by concern under `js/rt/async/`, and this file is the barrel that pins
// the `rt:async` export name-set.

import { join } from './async/join.js'
import { waitGroup } from './async/waitgroup.js'
import { semaphore } from './async/semaphore.js'
import { Scope, scope } from './async/scope.js'

export { join, Scope, scope, semaphore, waitGroup }
