// rt:net native bridge — the single `core.op` seam and the op names.

/** @returns {any} the runtime bridge, or undefined outside jsrex. */
export function coreBridge() {
  return globalThis.core
}

/** Call a native op. Throws a clear error when there is no runtime. */
export function native(name, ...args) {
  const core = coreBridge()
  if (!core || typeof core.op !== 'function') {
    throw new Error(`rt:net: native bridge unavailable for ${name} (run under jsrex)`)
  }
  return core.op(name, ...args)
}

// Op names owned by rt-net (contracts.md §2). Kept in sync with
// `crates/rt-net/src/lib.rs::ops`.
export const OPS = {
  serve: 'op_net_serve',
  fetch: 'op_net_fetch',
  fetchUploadRegister: 'op_net_fetch_upload_register',
  fetchUpload: 'op_net_fetch_upload',
  fetchUploadCancel: 'op_net_fetch_upload_cancel',
  sse: 'op_net_sse',
  sseNew: 'op_net_sse_new',
  connections: 'op_net_connections',
  close: 'op_net_close',
  drain: 'op_net_drain',
  submit: 'op_net_submit',
  respond: 'op_net_respond',
  requestForward: 'op_net_request_forward',
  requestTake: 'op_net_request_take',
  requestWait: 'op_net_request_wait',
  requestRespond: 'op_net_request_respond',
  handoff: 'op_net_handoff',
  adopted: 'op_net_adopted',
  wsConnect: 'op_net_ws_connect',
  wsRecv: 'op_net_ws_recv',
  wsSend: 'op_net_ws_send',
  wsPing: 'op_net_ws_ping',
  wsClose: 'op_net_ws_close',
  wsUpgrade: 'op_net_ws_upgrade',
  wsEvents: 'op_net_ws_events',
  wsServerSend: 'op_net_ws_server_send',
  wsServerPing: 'op_net_ws_server_ping',
  wsServerClose: 'op_net_ws_server_close',
  udpBind: 'op_net_udp_bind',
  udpConnect: 'op_net_udp_connect',
  udpSend: 'op_net_udp_send',
  udpRecv: 'op_net_udp_recv',
  udpClose: 'op_net_udp_close',
  udpHandoff: 'op_net_udp_handoff',
  udpAdopt: 'op_net_udp_adopt',
  unixConnect: 'op_net_unix_connect',
  unixSend: 'op_net_unix_send',
  unixRecv: 'op_net_unix_recv',
  unixClose: 'op_net_unix_close',
  unixCancel: 'op_net_unix_cancel',
  unixCloseFd: 'op_net_unix_close_fd',
  streamListen: 'op_net_stream_listen',
  streamAccept: 'op_net_stream_accept',
  streamCancel: 'op_net_stream_accept_cancel',
  streamClose: 'op_net_stream_close',
  streamPeerCred: 'op_net_stream_peer_cred',
  streamPeerAddr: 'op_net_stream_peer_addr',
  streamSetNodelay: 'op_net_stream_set_nodelay',
  tcpConnectNew: 'op_net_tcp_connect_new',
  tcpConnect: 'op_net_tcp_connect',
  tcpConnectCancel: 'op_net_tcp_connect_cancel',
  unixDgramBind: 'op_net_unix_dgram_bind',
  unixDgramSend: 'op_net_unix_dgram_send',
  unixDgramRecv: 'op_net_unix_dgram_recv',
  unixDgramCancel: 'op_net_unix_dgram_cancel',
  unixDgramClose: 'op_net_unix_dgram_close',
}
