// rt:http native bridge — the single `core.op` seam and the op names.

/** @returns {any} the runtime bridge, or undefined outside jsrex. */
export function coreBridge() {
  return globalThis.core
}

/** Call a native op. Throws a clear error when there is no runtime. */
export function native(name, ...args) {
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') {
    throw new Error(`rt:http: native bridge unavailable for ${name} (run under jsrex)`)
  }
  return core.op(name, ...args)
}

// Op names owned by rt-http (contracts.md §2). Kept in sync with
// `crates/rt-http/src/lib.rs::ops`.
export const OPS = {
  serve: 'op_http_serve',
  fetch: 'op_http_fetch',
  fetchUploadRegister: 'op_http_fetch_upload_register',
  fetchUpload: 'op_http_fetch_upload',
  fetchUploadCancel: 'op_http_fetch_upload_cancel',
  dispatch: 'op_http_dispatch',
  respond: 'op_http_respond',
  connections: 'op_http_connections',
  close: 'op_http_close',
  reload: 'op_http_reload',
  tunnel: 'op_http_tunnel',
  handoff: 'op_http_handoff',
  adopted: 'op_http_adopted',
  sseNew: 'op_http_sse_new',
  sse: 'op_http_sse',
  wsConnect: 'op_http_ws_connect',
  wsRecv: 'op_http_ws_recv',
  wsSend: 'op_http_ws_send',
  wsPing: 'op_http_ws_ping',
  wsClose: 'op_http_ws_close',
  wsUpgrade: 'op_http_ws_upgrade',
  wsEvents: 'op_http_ws_events',
  wsServerSend: 'op_http_ws_server_send',
  wsServerPing: 'op_http_ws_server_ping',
  wsServerClose: 'op_http_ws_server_close',
}
