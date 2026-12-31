// rt:net — networking and the pragmatic Web API subset (Track D).
//
//   import { serve, fetch, Request, Response, Headers, ServerSentEvent, sse }
//     from 'rt:net'
//
// Plain ESM, no build step. This module reaches native code ONLY through the
// single bridge `core.op(name, ...args)` (contracts.md §3); JS never sees an fd,
// pointer or native handle. Native event sources never call back one event at a
// time — rt-core drains a whole tick and hands the batch to `__dispatch`.
//
// The loader maps `rt:net` to this file (rt-core::module_path); the surface is
// split by concern under `js/rt/net/`, and this file is the barrel that pins the
// `rt:net` export name-set.

import { Headers } from './net/headers.js'
import { file } from './net/file.js'
import { Request } from './net/request.js'
import { Response } from './net/response.js'
import { ServerSentEvent } from './net/event.js'
import { EventSource } from './net/event-source.js'
import { sse } from './net/sse.js'
import { adoptSocket, serve } from './net/server.js'
import { servers } from './net/servers.js'
import { WebSocket } from './net/websocket.js'
import { ServerWebSocket, upgrade } from './net/socket.js'
import { udp, UdpSocket } from './net/udp.js'
import { unix, UnixListener, UnixSocket } from './net/unix.js'
import { UnixDatagram } from './net/dgram.js'
import { tcp, TcpListener, TcpSocket } from './net/tcp.js'
import { __dispatch } from './net/dispatch.js'
import { flushServers } from './net/flush.js'
import { fetch } from './net/fetch.js'
import { router } from './net/router.js'
import { proxy } from './net/proxy.js'
import { adoptRequests } from './net/forward.js'

export {
  __dispatch,
  adoptRequests,
  adoptSocket,
  EventSource,
  fetch,
  file,
  flushServers,
  Headers,
  proxy,
  Request,
  Response,
  router,
  serve,
  servers,
  ServerSentEvent,
  ServerWebSocket,
  sse,
  tcp,
  TcpListener,
  TcpSocket,
  udp,
  UdpSocket,
  unix,
  UnixDatagram,
  UnixListener,
  UnixSocket,
  upgrade,
  WebSocket,
}

// Let the runtime loop reach the dispatcher without importing this module
// explicitly (the loop glue is a plain bootstrap script).
globalThis.__flushNet = flushServers
