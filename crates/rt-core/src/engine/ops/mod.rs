//! The engine's op handlers, grouped by the crate that owns them
//! (`contracts.md` §2), plus the `deno_core::extension!` registration.
//!
//! Each handler is a thin `#[op2]` wrapper over a base crate's Rust API that
//! reports through `rt_signals`; `rt-core` only composes them.

use self::bus::*;
use self::cells::*;
use self::cells_sql::*;
use self::compile::*;
use self::core::*;
use self::fetch::*;
use self::http::*;
use self::http_fetch::*;
use self::http_identities::*;
use self::http_respond::*;
use self::inspect::*;
use self::io::*;
use self::net::*;
use self::net_udp::*;
use self::net_unix::*;
use self::net_ws::*;
use self::os::*;
use self::proc::*;
use self::quic::*;
use self::r#async::*;
use self::ring::*;
use self::signals::*;
#[cfg(feature = "stun")]
use self::stun::*;
use self::test::*;
#[cfg(feature = "stun")]
use self::turn::*;
use crate::engine::arena::{op_core_arena, op_core_release};

#[path = "async.rs"]
pub(crate) mod r#async;
pub(crate) mod bus;
pub(crate) mod cells;
pub(crate) mod cells_reply;
pub(crate) mod cells_sql;
pub(crate) mod cells_state;
pub(crate) mod compile;
pub(crate) mod core;
pub(crate) mod fetch;
pub(crate) mod http;
pub(crate) mod http_fetch;
pub(crate) mod http_identities;
pub(crate) mod http_respond;
pub(crate) mod inspect;
pub(crate) mod io;
pub(crate) mod net;
pub(crate) mod net_udp;
pub(crate) mod net_unix;
pub(crate) mod net_ws;
pub(crate) mod os;
pub(crate) mod proc;
pub(crate) mod quic;
pub(crate) mod ring;
pub(crate) mod signals;
#[cfg(feature = "stun")]
pub(crate) mod stun;
pub(crate) mod test;
#[cfg(feature = "stun")]
pub(crate) mod turn;
pub(crate) mod web;
pub(crate) mod ws_slot;

deno_core::extension!(
    jsrex_core,
    ops = [
        op_core_print,
        op_core_timer_sleep,
        op_core_wait,
        op_core_tasks,
        op_core_wake,
        op_core_ring_stats,
        op_core_entry,
        op_core_program,
        op_core_transform_jsx,
        op_core_arena,
        op_core_release,
        op_core_compile_bundle,
        op_core_asset_read,
        op_core_inspect_open,
        op_core_inspect_send,
        op_core_inspect_poll,
        op_core_inspect_close,
        op_shared_buffer_share,
        op_shared_buffer_view,
        op_bus_open,
        op_bus_join,
        op_bus_leave,
        op_bus_subscribe,
        op_bus_unsubscribe,
        op_bus_publish,
        op_bus_drain,
        op_bus_release,
        op_bus_stats,
        op_sig_drain,
        op_sig_cell_read,
        op_sig_cell_rich,
        op_sig_cell_fetch,
        op_sig_shared_open,
        op_sig_shared_write,
        op_sig_shared_open_bytes,
        op_sig_shared_write_bytes,
        op_ring_openat,
        op_ring_read,
        op_ring_write,
        op_ring_statx,
        op_ring_accept,
        op_ring_recv,
        op_ring_send,
        op_ring_connect,
        op_ring_timeout,
        op_ring_cancel,
        op_ring_wait_fd,
        op_ring_drain,
    ],
);

deno_core::extension!(
    jsrex_cells,
    ops = [
        op_cell_open,
        op_cell_get,
        op_cell_put,
        op_cell_put_if,
        op_cell_delete,
        op_cell_delete_if,
        op_cell_scan,
        op_cell_scan_page,
        op_cell_stat,
        op_cell_list,
        op_cell_destroy,
        op_cell_restore,
        op_cell_trash,
        op_cell_purge,
        op_cell_history,
        op_cell_commit,
        op_cell_watch,
        op_cell_drain,
        op_cell_next,
        op_cell_unwatch,
        op_cell_snapshot,
        op_cell_export,
        op_cell_export_snapshot,
        op_cell_apply,
        op_cell_apply_snapshot,
        op_cell_replace_snapshot,
        op_cell_apply_path,
        op_cell_evict,
        op_cell_close,
        op_cell_lease,
        op_cell_renew,
        op_cell_release,
        op_cell_owner,
        op_cell_quarantine,
        op_cell_quarantined,
        op_cell_sql_batch,
        op_cell_sql_query,
        op_cell_sql_migrate,
    ],
);

deno_core::extension!(
    jsrex_net,
    ops = [
        op_net_serve,
        op_net_fetch,
        op_net_fetch_upload_register,
        op_net_fetch_upload,
        op_net_fetch_upload_cancel,
        op_net_sse,
        op_net_sse_new,
        op_net_connections,
        op_net_close,
        op_net_handoff,
        op_net_adopted,
        op_net_adopted_wait,
        op_net_drain,
        op_net_submit,
        op_net_respond,
        op_net_stream_open,
        op_net_stream_credit,
        op_net_stream_write,
        op_net_stream_cancel,
        op_net_request_forward_id,
        op_net_request_forward,
        op_net_request_forward_cancel,
        op_net_request_take,
        op_net_request_wait,
        op_net_request_respond,
        op_net_body_register,
        op_net_file_info,
        op_net_request_pull,
        op_net_request_cancel,
        op_net_ws_connect,
        op_net_ws_recv,
        op_net_ws_send,
        op_net_ws_ping,
        op_net_ws_close,
        op_net_ws_upgrade,
        op_net_ws_events,
        op_net_ws_server_send,
        op_net_ws_server_ping,
        op_net_ws_server_close,
        op_net_udp_bind,
        op_net_udp_connect,
        op_net_udp_send,
        op_net_udp_recv,
        op_net_udp_close,
        op_net_udp_handoff,
        op_net_udp_adopt,
        op_net_unix_connect,
        op_net_unix_send,
        op_net_unix_recv,
        op_net_unix_close,
        op_net_unix_cancel,
        op_net_unix_close_fd,
        op_net_stream_listen,
        op_net_stream_accept,
        op_net_stream_accept_cancel,
        op_net_stream_close,
        op_net_stream_peer_cred,
        op_net_stream_peer_addr,
        op_net_stream_set_nodelay,
        op_net_tcp_connect_new,
        op_net_tcp_connect,
        op_net_tcp_connect_cancel,
        op_net_unix_dgram_bind,
        op_net_unix_dgram_send,
        op_net_unix_dgram_recv,
        op_net_unix_dgram_cancel,
        op_net_unix_dgram_close,
    ],
);

deno_core::extension!(
    jsrex_http,
    ops = [
        op_http_serve,
        op_http_fetch,
        op_http_fetch_upload_register,
        op_http_fetch_upload,
        op_http_fetch_upload_cancel,
        op_http_dispatch,
        op_http_respond,
        op_http_stream_open,
        op_http_stream_credit,
        op_http_stream_write,
        op_http_stream_cancel,
        op_http_request_pull,
        op_http_request_all_state,
        op_http_request_take,
        op_http_request_body_own,
        op_http_request_body_release,
        op_http_request_cancel,
        op_http_connections,
        op_http_close,
        op_http_reload,
        op_http_set_identities,
        op_http_tunnel,
        op_http_handoff,
        op_http_adopted,
        op_http_adopted_wait,
        op_http_sse_new,
        op_http_sse,
        op_http_ws_connect,
        op_http_ws_recv,
        op_http_ws_send,
        op_http_ws_ping,
        op_http_ws_close,
        op_http_ws_upgrade,
        op_http_ws_events,
        op_http_ws_server_send,
        op_http_ws_server_ping,
        op_http_ws_server_close,
    ],
);

deno_core::extension!(
    jsrex_quic,
    ops = [
        op_quic_serve,
        op_quic_dispatch,
        op_quic_respond,
        op_quic_connections,
        op_quic_close,
        op_quic_set_identities,
        op_quic_fetch,
    ],
);

#[cfg(feature = "stun")]
deno_core::extension!(
    jsrex_stun,
    ops = [
        op_stun_bind,
        op_stun_serve,
        op_stun_serve_run,
        op_stun_serve_close,
        op_turn_allocate,
        op_turn_refresh,
        op_turn_create_permission,
        op_turn_channel_bind,
        op_turn_send,
        op_turn_recv,
        op_turn_close,
        op_turn_serve,
        op_turn_serve_run,
        op_turn_serve_close,
    ],
);

deno_core::extension!(
    jsrex_io,
    ops = [
        op_io_open,
        op_io_read,
        op_io_write,
        op_io_stat,
        op_io_read_dir,
        op_io_read_file,
        op_io_write_file,
        op_io_file_signal,
        op_io_env_signal,
        op_io_mkdir,
        op_io_chmod,
        op_io_rename,
        op_io_append_file,
        op_io_remove,
        op_io_env,
        op_io_write_fd,
        op_io_close_fd,
        op_io_dup_fd,
    ],
);

deno_core::extension!(
    jsrex_os,
    ops = [
        op_os_time_signal,
        op_os_proc_signal,
        op_os_on_signal,
        op_io_trace_enabled,
        op_os_metrics,
        op_os_args,
        op_os_unwatch,
        op_os_which,
        op_os_exe,
        op_os_expect_block,
        op_os_exit,
        op_os_exec,
        op_os_kill_pid,
        op_os_uid,
        op_os_gid,
        op_os_spawn,
        op_os_read,
        op_os_write,
        op_os_close_stdin,
        op_os_kill,
        op_os_wait,
        op_os_output,
        op_os_status,
    ],
);

deno_core::extension!(
    jsrex_async,
    ops = [
        op_async_scope_new,
        op_async_scope_dispose,
        op_async_scope_track,
        op_async_join,
        op_async_waitgroup_new,
        op_async_waitgroup_add,
        op_async_waitgroup_done,
        op_async_waitgroup_wait,
        op_async_semaphore_new,
        op_async_semaphore_acquire,
        op_async_semaphore_release,
    ],
);

deno_core::extension!(
    jsrex_test,
    ops = [
        op_test_mock_register,
        op_test_mock_origin,
        op_test_resolve,
        op_test_report,
        op_test_snapshot,
    ],
);
