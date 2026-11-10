// rt:http — HTTP/S over the ring (Track K).
//
//   import { serve, fetch, sse } from 'rt:http'
//
// Plain ESM, no build step. This module reaches native code ONLY through the
// single bridge `core.op(name, ...args)` (contracts.md §3); JS never sees an fd,
// pointer or native handle. Decrypted bodies arrive as `BufRef`s and are aliased
// with a `Uint8Array` view over the arena — no copy (CONTRACTS §7).
//
// `serve`/`fetch` are HTTPS-aware **supersets** of `rt:net`: an HTTPS config/URL
// goes through `op_http_*`, anything plaintext is delegated to `rt:net`. The
// Web API types (`Request`/`Response`/`Headers`/`ServerSentEvent`) are reused
// from `rt:net`; only the transport differs.
//
// The loader maps `rt:http` to this file (rt-core::module_path); the surface is
// split by concern under `js/rt/http/`, and this file is the barrel that pins the
// `rt:http` export name-set.

import { Headers, Request, Response, ServerSentEvent, upgrade } from './net.js'
import { serve } from './http/serve.js'
import { tunnel } from './http/tunnel.js'
import { fetch } from './http/fetch.js'
import { sse } from './http/sse.js'
import { compose, middleware, pipeline, postware, preware } from './http/middleware.js'
import { parseCookies, serializeCookie } from './http/cookie.js'
import { __dispatch } from './http/dispatch.js'
import { flushHttpDispatch, flushHttpRespond } from './http/flush.js'

// Re-export the Web API types so `import { serve, Request } from 'rt:http'`
// works; `rt:std` takes its `serve`/`fetch`/`sse` from this module. `upgrade` is
// the shared (transport-agnostic) server WebSocket upgrade.
export {
  __dispatch,
  compose,
  fetch,
  flushHttpDispatch,
  flushHttpRespond,
  Headers,
  middleware,
  parseCookies,
  pipeline,
  postware,
  preware,
  Request,
  Response,
  serializeCookie,
  serve,
  ServerSentEvent,
  sse,
  tunnel,
  upgrade,
}

// Let the runtime loop reach the dispatcher without importing this module.
globalThis.__flushHttpDispatch = flushHttpDispatch
globalThis.__flushHttpRespond = flushHttpRespond
