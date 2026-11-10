// Web-standard globals that live as modules. `rt-core` evaluates this module
// once at boot (before the entry module), so scripts and the REPL get `fetch`,
// `Request`, `Response`, `Headers`, `WebSocket` and `EventSource` on `globalThis`
// exactly as a browser or Deno does, without an import. `fetch` comes from
// `rt:http` so a global `https://` request uses TLS (as a browser/Deno would);
// the classes come from `rt:net`. This module only publishes them.
//
// The non-module Web globals (`crypto`, `URL`, `Blob`, `performance`, timers,
// `AbortSignal`, streams, ...) are installed by the boot fragments in
// `engine/boot.rs` and are already global.

import { fetch } from './http.js'
import { EventSource, Headers, Request, Response, WebSocket } from './net.js'

globalThis.fetch = fetch
globalThis.Request = Request
globalThis.Response = Response
globalThis.Headers = Headers
globalThis.WebSocket = WebSocket
globalThis.EventSource = EventSource
