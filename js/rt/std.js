// rt:std — the headline surface (contracts.md §3).
//
//   import { serve, fileSignal, computed, html } from 'rt:std'
//
// The reactive primitives (`signal`/`computed`/`effect`/`batch`) are re-exported
// straight from `rt:signals`; the runtime-backed pieces are the live surfaces of
// each API track. Every module below reaches native code only through the single
// bridge `core.op(name, ...args)` (contracts.md §3).
//
// `rt:ui` (and therefore `html`) is not re-exported here; import it from `rt:ui`.

// --- live: reactive primitives (Track C) -----------------------------------
export { batch, computed, effect, signal } from './signals.js'

// --- live: API surfaces (Tracks D–I) ---------------------------------------
export * from './net.js' //  serve, fetch, Request, Response, Headers, sse, …
// HTTPS-aware supersets (Track K): `serve({ port, tls: { cert, key } })` and
// `fetch('https://…')`. Explicitly preferred over `rt:net`'s plaintext versions,
// which they delegate to for non-TLS.
export { fetch, parseCookies, serializeCookie, serve, sse, tunnel } from './http.js'
export * from './io.js' //   readFile, writeFile, stat, readDir, fileSignal, envSignal
export * from './config.js' // loadConfig, configDir, configFile, stateDir
export * from './os.js' //   timeSignal, procSignal, onSignal, metrics, args, unwatch
export * from './process.js' // Command, ChildProcess, sh, signalName, …
export * from './async.js' // join, waitGroup, semaphore, scope, Scope
export * from './workers.js' // Worker, parentPort, …
export { Cell, cells } from './cells.js' // durable cells
export * from './apps.js' //  openApps, runApp
export * from './deploy.js' //  deploy, packBundle, parseBundle
export * from './ffi.js' //  dlopen, pointer, parseSignature, …
