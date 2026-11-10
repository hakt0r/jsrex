// rt:http server WebSocket — the TLS binding of the shared server socket engine.
//
// The HTTPS `serve({ tls })` path shares `js/rt/net/socket.js`'s upgrade, socket
// and frame-routing code; only the op names differ (`op_http_ws_*` vs
// `op_net_ws_*`). A server entry carries this op set as its `ops`, so the shared
// `upgrade(request)` picks it up, and `flushUpgrades`/`deliverFrames` here drive
// the HTTP op names for the TLS `Server`'s upgrade/events seam.

import { deliverFrames as deliver, flushUpgrades as flush, wsOps } from '../net/socket.js'
import { OPS } from './bridge.js'

export const WS = wsOps(OPS)

export const flushUpgrades = (core, serverId, upgrades) => flush(core, serverId, upgrades, WS)

export const deliverFrames = (core, serverId, entry) => deliver(core, serverId, entry, WS)
